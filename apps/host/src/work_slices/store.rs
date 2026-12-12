use super::graph::{Declaration, Graph};
use crate::builds::git;
use rusqlite::{
    Connection, Error, OpenFlags, OptionalExtension, Result, TransactionBehavior, params,
};
use serde::Serialize;
use std::{collections::BTreeMap, path::PathBuf, sync::Arc, time::Duration};
use uuid::Uuid;

#[derive(Clone)]
pub(super) struct Store(pub Arc<PathBuf>);

impl Store {
    pub async fn db<T, F>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let data = self.0.clone();
        tokio::task::spawn_blocking(move || {
            let mut db = Connection::open_with_flags(
                data.join("host.sqlite3"),
                OpenFlags::SQLITE_OPEN_READ_WRITE,
            )?;
            db.busy_timeout(Duration::from_secs(2))?;
            db.pragma_update(None, "foreign_keys", true)?;
            f(&mut db)
        })
        .await
        .map_err(|_| Error::InvalidQuery)?
    }
}

pub(super) fn uuid(s: &str) -> Option<String> {
    let id = Uuid::try_parse(s).ok()?;
    (s.len() == 36 && id.get_version_num() == 4 && id.get_variant() == uuid::Variant::RFC4122)
        .then(|| id.to_string())
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Member {
    pub id: String,
    pub base_branch: String,
    pub base_commit: String,
    pub branch: String,
    pub location: String,
    pub path: String,
    pub directory_id: String,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Ledger {
    pub mission: String,
    pub build: String,
    pub revision: u32,
    pub specification: String,
    pub members: Vec<Member>,
}

// Check the complete gate and exact membership inside the caller's snapshot.
pub(super) fn ledger(c: &Connection, build: &str) -> Result<Option<Ledger>> {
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

pub(super) struct Intent {
    pub ledger: Ledger,
    pub operation: String,
}

pub(super) fn begin(db: &mut Connection) -> Result<Option<Intent>> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let build: Option<String> = tx.query_row(
        "SELECT b.build_id FROM build_authorizations b JOIN mission_approvals a USING(mission_id)
         LEFT JOIN slice_generations g USING(build_id)
         WHERE b.state='ready' AND g.build_id IS NULL ORDER BY a.sequence LIMIT 1",
        [],
        |r| r.get(0),
    ).optional()?;
    let Some(build) = build else { return Ok(None) };
    let ledger = ledger(&tx, &build)?.ok_or(Error::InvalidQuery)?;
    let operation = Uuid::new_v4().to_string();
    tx.execute(
        "INSERT INTO slice_generations(build_id,operation_id,state) VALUES(?,?,'planning')",
        params![build, operation],
    )?;
    tx.commit()?;
    Ok(Some(Intent { ledger, operation }))
}

pub(super) type Submission = std::result::Result<String, &'static str>;

pub(super) fn finish(db: &mut Connection, intent: &Intent, result: &Submission) -> Result<()> {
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
pub(super) struct Snapshot {
    pub build_id: String,
    pub graph_state: String,
    pub error_code: Option<String>,
    pub slices: Vec<Published>,
}

#[derive(Serialize)]
pub(super) struct Published {
    #[serde(flatten)]
    pub declaration: Declaration,
    pub state: String,
    pub attempt: Option<Attempt>,
}

#[derive(Serialize, Clone, PartialEq, Eq)]
pub(super) struct Attempt {
    pub attempt_id: String,
    pub base_commit: String,
    pub branch: String,
    pub error_code: Option<String>,
    #[serde(skip)]
    pub path: String,
    #[serde(skip)]
    pub directory_id: Option<String>,
}

pub(super) enum Lookup {
    MissingMission,
    MissingBuild,
    Found(Snapshot),
}

pub(super) fn lookup(c: &Connection, mid: &str) -> Result<Lookup> {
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
        let graph: Graph = serde_json::from_str(&raw).map_err(|_| Error::InvalidQuery)?;
        for declaration in graph.slices {
            let (state, attempt) = match attempts.remove(&declaration.id) {
                Some((pid, state, a)) if pid == declaration.project_id => (state, Some(a)),
                Some(_) => return Err(Error::InvalidQuery),
                None => ("pending".into(), None),
            };
            slices.push(Published {
                declaration,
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
