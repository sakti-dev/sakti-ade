use super::graph::{Declaration, Graph};
use crate::{builds::git, db};
#[cfg(test)]
use rusqlite::TransactionBehavior;
use rusqlite::{Connection, Error, OptionalExtension, Result, params};
use sakti_protocol::AgentSelection;
use serde::Serialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};
use uuid::Uuid;

#[derive(Clone)]
pub(crate) struct Store(pub Arc<PathBuf>);

impl Store {
    pub async fn db<T, F>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let data = self.0.clone();
        tokio::task::spawn_blocking(move || {
            let mut db = db::open(data.join("host.sqlite3"), db::Policy::Worker)?;
            f(&mut db)
        })
        .await
        .map_err(|_| Error::InvalidQuery)?
    }
}

pub(crate) fn uuid(s: &str) -> Option<String> {
    let id = Uuid::try_parse(s).ok()?;
    (s.len() == 36 && id.get_version_num() == 4 && id.get_variant() == uuid::Variant::RFC4122)
        .then(|| id.to_string())
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Member {
    pub id: String,
    pub base_branch: String,
    pub base_commit: String,
    pub branch: String,
    pub location: String,
    pub path: String,
    pub directory_id: String,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Ledger {
    pub mission: String,
    pub build: String,
    pub revision: u32,
    pub specification: String,
    pub members: Vec<Member>,
}

// Check the complete gate and exact membership inside the caller's snapshot.
pub(crate) fn ledger(c: &Connection, build: &str) -> Result<Option<Ledger>> {
    let row = c.query_row(
        "SELECT b.mission_id,b.revision,b.specification FROM build_authorizations b
         JOIN mission_delivery_gate d USING(mission_id,build_id)
         WHERE b.build_id=? AND b.state='ready' AND d.approved_revision=b.revision
           AND d.spec_revision=b.revision
           AND NOT EXISTS (SELECT 1 FROM build_members m WHERE m.build_id=b.build_id AND m.state!='ready')
           AND (SELECT count(*) FROM build_members m WHERE m.build_id=b.build_id) =
               (SELECT count(*) FROM mission_members m WHERE m.mission_id=b.mission_id)",
        [build],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?, r.get::<_, String>(2)?)),
    ).optional()?;
    let Some((mission, revision, specification)) = row else {
        return Ok(None);
    };
    let mut q = c.prepare(
        "SELECT m.project_id,m.base_branch,m.base_commit,m.branch,m.location,m.path,m.directory_id,
                a.project_id IS NOT NULL
         FROM build_members m LEFT JOIN mission_members a ON a.mission_id=? AND a.project_id=m.project_id
         WHERE m.build_id=? ORDER BY m.project_id",
    )?;
    let members = q
        .query_map(params![mission, build], |r| {
            if !r.get::<_, bool>(7)? {
                return Err(Error::InvalidQuery);
            }
            Ok(Member {
                id: r.get(0)?,
                base_branch: r.get(1)?,
                base_commit: r.get(2)?,
                branch: r.get(3)?,
                location: r.get(4)?,
                path: r.get(5)?,
                directory_id: r.get(6)?,
            })
        })?
        .collect::<Result<Vec<_>>>()?;
    if uuid(&mission).as_ref() != Some(&mission)
        || uuid(build).as_deref() != Some(build)
        || !(1..=8).contains(&members.len())
        || members.iter().any(|m| {
            uuid(&m.id).as_ref() != Some(&m.id)
                || m.branch != format!("sakti/m/{mission}/{}", m.id)
                || !git::branch(&m.base_branch)
                || !git::oid(&m.base_commit)
        })
    {
        return Err(Error::InvalidQuery);
    }
    Ok(Some(Ledger {
        mission,
        build: build.into(),
        revision,
        specification,
        members,
    }))
}

#[cfg(test)]
pub(crate) struct Intent {
    pub ledger: Ledger,
    pub operation: String,
}

#[cfg(test)]
pub(crate) fn begin(db: &mut Connection) -> Result<Option<Intent>> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let candidates = tx.prepare(
        "SELECT b.build_id FROM build_authorizations b JOIN mission_approvals a USING(mission_id)
         LEFT JOIN slice_generations g USING(build_id)
         WHERE b.state='ready' AND g.build_id IS NULL ORDER BY a.sequence",
    )?.query_map([],|r|r.get::<_,String>(0))?.collect::<Result<Vec<_>>>()?;
    let mut next = None;
    for id in candidates {
        if enabled(&tx, &id)? {
            next = Some(id);
            break;
        }
    }
    let Some(build) = next else { return Ok(None) };
    let ledger = ledger(&tx, &build)?.ok_or(Error::InvalidQuery)?;
    let operation = Uuid::new_v4().to_string();
    tx.execute(
        "INSERT INTO slice_generations(build_id,operation_id,state) VALUES(?,?,'planning')",
        params![build, operation],
    )?;
    tx.commit()?;
    Ok(Some(Intent { ledger, operation }))
}

#[cfg(test)]
pub(crate) type Submission = std::result::Result<String, &'static str>;

#[cfg(test)]
pub(crate) fn finish(db: &mut Connection, intent: &Intent, result: &Submission) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (state, error, graph) = match result {
        Ok(json) if ledger(&tx, &intent.ledger.build)?.as_ref() == Some(&intent.ledger) => {
            ("ready", None, Some(json))
        }
        Ok(_) => ("failed", Some("project_unavailable"), None),
        Err("host_interrupted") => ("interrupted", Some("host_interrupted"), None),
        Err(code) => ("failed", Some(*code), None),
    };
    if tx.execute(
        "UPDATE slice_generations SET state=?,error_code=?,graph=?
         WHERE build_id=? AND operation_id=? AND state='planning'",
        params![state, error, graph, intent.ledger.build, intent.operation],
    )? != 1
    {
        return Err(Error::InvalidQuery);
    }
    tx.commit()
}

#[derive(Serialize)]
pub(crate) struct Snapshot {
    pub build_id: String,
    pub graph_state: String,
    pub error_code: Option<String>,
    pub slices: Vec<Published>,
}

#[derive(Serialize)]
pub(crate) struct Published {
    #[serde(flatten)]
    pub(super) declaration: Declaration,
    #[serde(flatten)]
    worker: Option<WorkerView>,
    pub state: String,
    pub attempt: Option<Attempt>,
    #[serde(skip)]
    pub(crate) retired: bool,
}

#[derive(Serialize, Clone, PartialEq, Eq)]
pub(crate) struct Attempt {
    pub attempt_id: String,
    pub base_commit: String,
    pub branch: String,
    pub error_code: Option<String>,
    #[serde(skip)]
    pub path: String,
    #[serde(skip)]
    pub directory_id: Option<String>,
}

pub(crate) enum Lookup {
    MissingMission,
    MissingBuild,
    Found(Snapshot),
}

pub(crate) fn lookup(c: &Connection, mid: &str) -> Result<Lookup> {
    let row = c
        .query_row(
            "SELECT b.build_id,coalesce(g.state,'pending'),g.error_code,g.graph
         FROM mission_approvals a LEFT JOIN build_authorizations b USING(mission_id)
         LEFT JOIN slice_generations g USING(build_id) WHERE a.mission_id=?",
            [mid],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            },
        )
        .optional()?;
    let Some((build, graph_state, error_code, graph)) = row else {
        return Ok(Lookup::MissingMission);
    };
    let Some(build_id) = build else {
        return Ok(Lookup::MissingBuild);
    };
    let mut attempts = BTreeMap::new();
    let mut q = c.prepare(
        "SELECT slice_id,project_id,state,attempt_id,base_commit,branch,error_code,path,directory_id
         FROM slice_attempts WHERE build_id=?",
    )?;
    let mut rows = q.query([&build_id])?;
    while let Some(r) = rows.next()? {
        let a = Attempt {
            attempt_id: r.get(3)?,
            base_commit: r.get(4)?,
            branch: r.get(5)?,
            error_code: r.get(6)?,
            path: r.get(7)?,
            directory_id: r.get(8)?,
        };
        if uuid(&a.attempt_id).as_ref() != Some(&a.attempt_id)
            || a.branch != format!("sakti/w/{mid}/{}", a.attempt_id)
            || !git::oid(&a.base_commit)
        {
            return Err(Error::InvalidQuery);
        }
        attempts.insert(
            r.get::<_, String>(0)?,
            (r.get::<_, String>(1)?, r.get::<_, String>(2)?, a),
        );
    }
    let mut slices = Vec::new();
    if let Some(raw) = graph {
        let mut graph = super::graph::parse(&raw, |_| true).ok_or(Error::InvalidQuery)?;
        let mut retired = std::collections::BTreeSet::new();
        if installed(c)? {
            extend(c, &build_id, &mut graph, &mut retired)?;
        }
        for declaration in graph.slices {
            let (state, attempt) = match attempts.remove(&declaration.id) {
                Some((pid, state, a)) if pid == declaration.project_id => (state, Some(a)),
                Some(_) => return Err(Error::InvalidQuery),
                None => ("pending".into(), None),
            };
            slices.push(Published {
                retired: retired.contains(&declaration.id),
                declaration,
                worker: None,
                state,
                attempt,
            });
        }
    }
    if !attempts.is_empty() || uuid(&build_id).as_ref() != Some(&build_id) {
        return Err(Error::InvalidQuery);
    }
    Ok(Lookup::Found(Snapshot {
        build_id,
        graph_state,
        error_code,
        slices,
    }))
}

// Retain approved JSON bytes for v11 requests and legacy profile provenance.
pub(crate) fn approved_selection(c: &Connection, mid: &str) -> Result<(String, AgentSelection)> {
    let raw: String = c.query_row(
        "SELECT selection_json FROM mission_approvals WHERE mission_id=?",
        [mid],
        |row| row.get(0),
    )?;
    let approved = serde_json::from_str(&raw).map_err(|_| Error::InvalidQuery)?;
    Ok((raw, approved))
}

#[derive(Serialize)]
struct WorkerView {
    worker_selection: Value,
    worker_blocker: Option<String>,
}

pub(crate) fn selection_view(choice: &AgentSelection, explicit: bool, frozen: bool) -> Value {
    json!({
        "agent_id":choice.configuration.agent_id,
        "model":choice.configuration.model,
        "source":if explicit { "slice" } else { "mission_default" },
        "frozen":frozen
    })
}

// HTTP only. Use the same read transaction as lookup; don't reconcile or create
// attempts here, and don't require Worker tables in the v8/v9 scheduler.
pub(super) fn project(c: &Connection, mid: &str, graph: &mut Snapshot) -> Result<()> {
    if graph.slices.is_empty() {
        return Ok(());
    }
    let (_, approved) = approved_selection(c, mid)?;
    let installed: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='worker_control')",
        [],
        |r| r.get(0),
    )?;
    for item in &mut graph.slices {
        let d = &item.declaration;
        let bound = match &item.attempt {
            Some(a) if installed => c
                .query_row(
                    "SELECT k.selection_json,w.error_code FROM lifecycle_current_workers x
                 JOIN lifecycle_worker_attempts w USING(attempt_id,build_id,slice_id,project_id)
                 LEFT JOIN worker_control k USING(attempt_id)
                 WHERE x.build_id=? AND x.slice_id=? AND x.project_id=? AND x.attempt_id=?",
                    params![graph.build_id, d.id, d.project_id, a.attempt_id],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
                )
                .optional()?,
            _ => None,
        };
        let frozen = bound.is_some();
        let (choice, blocker) = match bound {
            Some((raw, code)) => (
                serde_json::from_str(&raw).map_err(|_| Error::InvalidQuery)?,
                code,
            ),
            None => (
                crate::lifecycle_contract::resolve_worker(d.worker.as_ref(), &approved),
                None,
            ),
        };
        item.worker = Some(WorkerView {
            worker_selection: selection_view(&choice, d.worker.is_some(), frozen),
            // A pre-creation failure is already reported on the tree attempt.
            worker_blocker: blocker.filter(|code| {
                item.attempt.as_ref().and_then(|a| a.error_code.as_ref()) != Some(code)
            }),
        });
    }
    Ok(())
}

// v8/v9 and the existing scheduling tests intentionally have no lifecycle tables.
pub(crate) fn installed(c: &Connection) -> Result<bool> {
    c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='lifecycle_state')",
        [],
        |r| r.get(0),
    )
}

pub(crate) fn enabled(c: &Connection, build: &str) -> Result<bool> {
    if !installed(c)? {
        return Ok(true);
    }
    c.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM lifecycle_state WHERE build_id=?
         AND (phase!='build' OR resume_required=1 OR blocker='leader_approval_required'))",
        [build],
        |r| r.get(0),
    )
}

fn extend(
    c: &Connection,
    build: &str,
    graph: &mut Graph,
    retired: &mut std::collections::BTreeSet<String>,
) -> Result<()> {
    use sakti_scheduler::{Mission, SliceState, schedule};
    let last = c
        .query_row(
            "SELECT round FROM lifecycle_state WHERE build_id=?",
            [build],
            |r| r.get::<_, u32>(0),
        )
        .optional()?
        .unwrap_or(1);
    let mut q =
        c.prepare("SELECT round,graph_json FROM lifecycle_rework WHERE build_id=? ORDER BY round")?;
    let mut rows = q.query([build])?;
    let mut round = 1u32;
    super::toolkit::apply_round(c, build, round, graph, retired)?;
    while let Some(row) = rows.next()? {
        round = round.checked_add(1).ok_or(Error::InvalidQuery)?;
        let raw: String = row.get(1)?;
        if raw.len() > 32 * 1024 {
            return Err(Error::InvalidQuery);
        }
        let supplemental: Vec<Declaration> =
            serde_json::from_str(&raw).map_err(|_| Error::InvalidQuery)?;
        if row.get::<_, u32>(0)? != round
            || round > last
            || !(1..=64).contains(&supplemental.len())
            || serde_json::to_value(&supplemental).ok()
                != serde_json::from_str::<serde_json::Value>(&raw).ok()
        {
            return Err(Error::InvalidQuery);
        }
        graph.slices.extend(supplemental);
        // Validate each prefix: a dependency on a future round is invalid.
        let mission = Mission {
            id: build.to_owned(),
            slices: graph
                .slices
                .iter()
                .filter(|s| !retired.contains(&s.id))
                .map(|s| s.scheduled(SliceState::Pending))
                .collect(),
        };
        let mut ids = std::collections::BTreeSet::new();
        if graph.slices.iter().any(|s| !ids.insert(&s.id)) {
            return Err(Error::InvalidQuery);
        }
        schedule(&[mission], 0, None).map_err(|_| Error::InvalidQuery)?;
        super::toolkit::apply_round(c, build, round, graph, retired)?;
    }
    if last != round {
        return Err(Error::InvalidQuery);
    }
    for s in &graph.slices {
        if !(1..=64).contains(&s.id.len())
            || !s
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            || s.depends_on.len() > 32
            || s.worker
                .as_ref()
                .is_some_and(|w| !crate::lifecycle_contract::valid_worker(w))
            || s.title.trim().is_empty()
            || s.title.len() > 128
            || s.objective.trim().is_empty()
            || s.objective.len() > 2048
            || !c.query_row(
                "SELECT EXISTS(SELECT 1 FROM build_members WHERE build_id=? AND project_id=?)",
                params![build, s.project_id],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Err(Error::InvalidQuery);
        }
    }
    Ok(())
}

impl Published {
    pub(crate) fn slice(&self) -> crate::lifecycle_contract::SliceDeclaration {
        self.declaration.clone()
    }
}
