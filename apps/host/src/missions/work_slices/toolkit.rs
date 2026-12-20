//! Build Leader authority over the current graph, inside the tool receipt's
//! IMMEDIATE transaction. The accepted baseline and repair-round rows are immutable.
use std::{collections::BTreeSet, path::PathBuf};

use rusqlite::{Connection, Error, OptionalExtension, Result, Transaction, params};
use sakti_scheduler::{Mission, SliceState, schedule};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    graph::{Declaration, Graph},
    store::{self, Lookup, Published, Snapshot},
};

type Retired = BTreeSet<String>;

pub(super) fn installed(db: &Connection) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table'
         AND name='toolkit_slice_changes')",
        [],
        |row| row.get(0),
    )
}

pub(crate) fn takeovers_installed(db: &Connection) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table'
         AND name='work_slice_takeovers')",
        [],
        |row| row.get(0),
    )
}

#[derive(Clone, Debug)]
pub(crate) struct TakeoverTarget {
    pub slice_id: String,
    pub project_id: String,
    pub attempt_id: String,
    pub path: PathBuf,
    pub directory_id: String,
    pub fenced_version: u64,
}

pub(crate) fn active_takeovers(db: &Connection, build: &str) -> Result<Vec<TakeoverTarget>> {
    if !takeovers_installed(db)? {
        return Ok(Vec::new());
    }
    let mut stmt = db.prepare(
        "SELECT t.slice_id, t.project_id, t.attempt_id, a.path, a.directory_id, t.fenced_version
         FROM work_slice_takeovers t
         JOIN lifecycle_worker_attempts a
           ON a.attempt_id = t.attempt_id
          AND a.build_id = t.build_id
          AND a.slice_id = t.slice_id
          AND a.project_id = t.project_id
         WHERE t.build_id = ? AND t.state = 'active'
         ORDER BY t.slice_id",
    )?;
    stmt.query_map([build], |r| {
        Ok(TakeoverTarget {
            slice_id: r.get(0)?,
            project_id: r.get(1)?,
            attempt_id: r.get(2)?,
            path: PathBuf::from(r.get::<_, String>(3)?),
            directory_id: r.get(4)?,
            fenced_version: r.get(5)?,
        })
    })?
    .collect()
}

pub(crate) fn active_takeover(
    db: &Connection,
    build: &str,
    slice_id: &str,
) -> Result<Option<TakeoverTarget>> {
    if !takeovers_installed(db)? {
        return Ok(None);
    }
    db.query_row(
        "SELECT t.slice_id, t.project_id, t.attempt_id, a.path, a.directory_id, t.fenced_version
         FROM work_slice_takeovers t
         JOIN lifecycle_worker_attempts a
           ON a.attempt_id = t.attempt_id
          AND a.build_id = t.build_id
          AND a.slice_id = t.slice_id
          AND a.project_id = t.project_id
         WHERE t.build_id = ? AND t.slice_id = ? AND t.state = 'active'",
        params![build, slice_id],
        |r| {
            Ok(TakeoverTarget {
                slice_id: r.get(0)?,
                project_id: r.get(1)?,
                attempt_id: r.get(2)?,
                path: PathBuf::from(r.get::<_, String>(3)?),
                directory_id: r.get(4)?,
                fenced_version: r.get(5)?,
            })
        },
    )
    .optional()
}

fn has_active_takeover(db: &Connection, build: &str, slice_id: &str) -> Result<bool> {
    if !takeovers_installed(db)? {
        return Ok(false);
    }
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM work_slice_takeovers WHERE build_id=? AND slice_id=? AND state='active')",
        params![build, slice_id],
        |r| r.get(0),
    )
}

fn takeover_view(db: &Connection, build: &str, slice_id: &str) -> Result<Option<Value>> {
    if !takeovers_installed(db)? {
        return Ok(None);
    }
    db.query_row(
        "SELECT owner_kind, state, reason, attempt_id, prior_version, fenced_version, summary, result_commit
         FROM work_slice_takeovers WHERE build_id=? AND slice_id=?",
        params![build, slice_id],
        |r| {
            let state: String = r.get(1)?;
            Ok(json!({
                "owner_kind": r.get::<_, String>(0)?,
                "state": state,
                "reason": r.get::<_, String>(2)?,
                "attempt_id": r.get::<_, String>(3)?,
                "prior_version": r.get::<_, u64>(4)?,
                "fenced_version": r.get::<_, u64>(5)?,
                "project": format!("slice:{slice_id}"),
                "summary": r.get::<_, Option<String>>(6)?,
                "result_commit": r.get::<_, Option<String>>(7)?,
            }))
        },
    )
    .optional()
}

pub(crate) fn retired_ids(db: &Connection, build: &str) -> Result<BTreeSet<String>> {
    if !installed(db)? {
        return Ok(BTreeSet::new());
    }
    db.prepare("SELECT slice_id FROM toolkit_slice_changes WHERE build_id=?")?
        .query_map([build], |r| r.get(0))?
        .collect()
}

pub(super) fn apply_round(
    db: &Connection,
    build: &str,
    round: u32,
    graph: &mut Graph,
    retired: &mut Retired,
) -> Result<()> {
    if !installed(db)? {
        return Ok(());
    }
    let mut q = db.prepare(
        "SELECT slice_id,action,replacements FROM toolkit_slice_changes
         WHERE build_id=? AND round=? ORDER BY rowid",
    )?;
    let mut rows = q.query(params![build, round])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let action: String = row.get(1)?;
        let replacements: Option<String> = row.get(2)?;
        match (action.as_str(), replacements) {
            ("cancel", None)
                if graph.slices.iter().any(|s| s.id == id) && retired.insert(id.clone()) => {}
            ("split", Some(raw)) if raw.len() <= 32 * 1024 => {
                let split = serde_json::from_str::<Vec<Declaration>>(&raw)
                    .map_err(|_| Error::InvalidQuery)?;
                split_graph(&mut graph.slices, retired, &id, split).ok_or(Error::InvalidQuery)?;
            }
            _ => return Err(Error::InvalidQuery),
        }
    }
    valid_graph(&graph.slices, retired)
        .then_some(())
        .ok_or(Error::InvalidQuery)
}

pub(super) fn valid_graph(graph: &[Declaration], retired: &Retired) -> bool {
    let ids = graph.iter().map(|s| s.id.as_str()).collect::<BTreeSet<_>>();
    if ids.len() != graph.len() || graph.len() > 512 {
        return false;
    }
    let mission = Mission {
        id: "leader".into(),
        slices: graph
            .iter()
            .filter(|s| !retired.contains(&s.id))
            .map(|s| s.scheduled(SliceState::Pending))
            .collect(),
    };
    mission.slices.is_empty() || schedule(&[mission], 0, None).is_ok()
}

fn split_graph(
    graph: &mut Vec<Declaration>,
    retired: &mut Retired,
    id: &str,
    mut proposed: Vec<Declaration>,
) -> Option<()> {
    let index = graph
        .iter()
        .position(|s| s.id == id && !retired.contains(id))?;
    let original = &graph[index];
    let old = graph.iter().map(|s| s.id.as_str()).collect::<BTreeSet<_>>();
    let ids = proposed.iter().map(|s| s.id.clone()).collect::<Vec<_>>();
    let names = ids.iter().map(String::as_str).collect::<BTreeSet<_>>();
    if !(1..=64).contains(&proposed.len())
        || names.len() != proposed.len()
        || proposed.iter().any(|s| {
            old.contains(s.id.as_str())
                || s.project_id != original.project_id
                || !(1..=64).contains(&s.id.len())
                || !s
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                || s.title.trim().is_empty()
                || s.title.len() > 128
                || s.objective.trim().is_empty()
                || s.objective.len() > 2048
                || s.worker
                    .as_ref()
                    .is_some_and(|w| !crate::lifecycle_contract::valid_worker(w))
                || s.depends_on.len() > 32
                || s.depends_on.iter().collect::<BTreeSet<_>>().len() != s.depends_on.len()
                || s.depends_on
                    .iter()
                    .any(|dep| !names.contains(dep.as_str()) && !original.depends_on.contains(dep))
        })
    {
        return None;
    }
    for replacement in &mut proposed {
        for predecessor in &original.depends_on {
            if !replacement.depends_on.contains(predecessor) {
                replacement.depends_on.push(predecessor.clone());
            }
        }
        if replacement.depends_on.len() > 32 {
            return None;
        }
    }
    for slice in graph
        .iter_mut()
        .filter(|s| s.id != id && !retired.contains(&s.id))
    {
        if let Some(index) = slice.depends_on.iter().position(|dep| dep == id) {
            slice.depends_on.splice(index..=index, ids.iter().cloned());
            if slice.depends_on.len() > 32 {
                return None;
            }
        }
    }
    retired.insert(id.to_owned());
    graph.splice(index + 1..index + 1, proposed);
    valid_graph(graph, retired).then_some(())
}

pub(super) fn descendants(snapshot: &Snapshot, id: &str) -> BTreeSet<String> {
    let mut affected = BTreeSet::from([id.to_owned()]);
    loop {
        let len = affected.len();
        for slice in &snapshot.slices {
            if !slice.retired
                && slice
                    .declaration
                    .depends_on
                    .iter()
                    .any(|p| affected.contains(p))
            {
                affected.insert(slice.declaration.id.clone());
            }
        }
        if affected.len() == len {
            return affected;
        }
    }
}

#[derive(Default)]
pub(super) struct Observed {
    pub(super) attempt: Option<String>,
    pub(super) state: Option<String>,
    pub(super) version: Option<u64>,
    pub(super) intent: Option<String>,
    safe: bool,
    pub(super) integrated: bool,
    pub(super) integration: bool,
    pub(super) unreaped: bool,
    pub(super) uncertain: bool,
}

impl Observed {
    pub(super) fn live(&self) -> bool {
        matches!(
            self.state.as_deref(),
            Some("starting" | "running" | "pausing")
        )
    }

    pub(super) fn unsettled(&self) -> bool {
        self.live() || self.unreaped || self.integration || self.uncertain
    }
}

pub(super) fn observe(db: &Connection, build: &str, slice: &Published) -> Result<Observed> {
    let key = params![build, slice.declaration.id, slice.declaration.project_id];
    let mut value = db
        .query_row(
            "SELECT a.attempt_id,a.state,a.version,c.intent,c.safe
         FROM lifecycle_current_workers w
         JOIN lifecycle_worker_attempts a USING(attempt_id,build_id,slice_id,project_id)
         JOIN worker_control c USING(attempt_id)
         WHERE w.build_id=? AND w.slice_id=? AND w.project_id=?",
            key,
            |r| {
                Ok(Observed {
                    attempt: Some(r.get(0)?),
                    state: Some(r.get(1)?),
                    version: Some(r.get(2)?),
                    intent: r.get(3)?,
                    safe: r.get(4)?,
                    ..Observed::default()
                })
            },
        )
        .optional()?
        .unwrap_or_default();
    if let Some(id) = &value.attempt
        && slice.attempt.as_ref().is_none_or(|a| &a.attempt_id != id)
    {
        return Err(Error::InvalidQuery);
    }
    let (integrated, integration, unreaped, uncertain) = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM lifecycle_integrations
                       WHERE build_id=?1 AND slice_id=?2 AND project_id=?3),
                EXISTS(SELECT 1 FROM wi_operations
                       WHERE build_id=?1 AND slice_id=?2 AND project_id=?3
                         AND state IN ('checking','applying','recovering')),
                EXISTS(SELECT 1 FROM worker_runs r
                       JOIN lifecycle_worker_attempts a USING(attempt_id)
                       WHERE a.build_id=?1 AND a.slice_id=?2 AND a.project_id=?3 AND r.reaped=0),
                EXISTS(SELECT 1 FROM lifecycle_worker_attempts a
                      JOIN lifecycle_current_workers w USING(attempt_id,build_id,slice_id,project_id)
                      WHERE a.build_id=?1 AND a.slice_id=?2 AND a.project_id=?3
                        AND a.error_code IN ('reap_unconfirmed','dispatch_uncertain'))",
        key,
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    value.integrated = integrated;
    value.integration = integration || (value.state.as_deref() == Some("completed") && !integrated);
    value.unreaped = unreaped;
    value.uncertain = uncertain;
    Ok(value)
}

// Verify counts current retired Workers separately from active graph winners.
pub(crate) fn retired_settled(
    db: &Connection,
    build: &str,
    slice: &Published,
) -> Result<Option<bool>> {
    let o = observe(db, build, slice)?;
    let terminal = matches!(
        o.state.as_deref(),
        None | Some("cancelled" | "failed" | "needs_attention")
    );
    Ok((slice.retired
        && slice.state != "preparing"
        && terminal
        && !o.integrated
        && !o.unsettled()
        && o.intent.is_none())
    .then_some(o.attempt.is_some()))
}

pub(crate) fn status(tx: &Transaction<'_>, mission: &str, build: &str) -> Result<Value> {
    let Lookup::Found(snapshot) = store::lookup(tx, mission)? else {
        return Ok(json!({"error":"stale"}));
    };
    if snapshot.build_id != build || !store::installed(tx)? {
        return Ok(json!({"error":"stale"}));
    }
    let gate = tx.query_row(
        "SELECT phase,round,version,resume_required,blocker FROM lifecycle_state WHERE build_id=?",
        [build],
        |r| Ok(json!({"phase":r.get::<_,String>(0)?,"round":r.get::<_,u32>(1)?,
            "version":r.get::<_,u64>(2)?,"resume_required":r.get::<_,bool>(3)?,
            "blocker":r.get::<_,Option<String>>(4)?})),
    ).optional()?;
    let mut slices = Vec::new();
    for s in &snapshot.slices {
        let observed = observe(tx, build, s)?;
        let takeover = takeover_view(tx, build, &s.declaration.id)?;
        let mut item = serde_json::to_value(s).map_err(|_| Error::InvalidQuery)?;
        item["worker_state"] = json!(observed.state);
        item["worker_version"] = json!(observed.version);
        item["worker_intent"] = json!(observed.intent);
        item["worker_safe"] = json!(observed.safe);
        item["integrated"] = json!(observed.integrated);
        item["unsettled"] = json!(observed.unsettled() || s.state == "preparing");
        item["retired"] = json!(s.retired);
        item["owner_kind"] = json!(if takeover.is_some() {
            "leader"
        } else {
            "worker"
        });
        if let Some(info) = takeover {
            item["takeover"] = info;
        }
        slices.push(item);
    }
    Ok(json!({"build_id":build,"graph_state":snapshot.graph_state,
        "error_code":snapshot.error_code,"gate":gate,"slices":slices}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    slice_id: String,
    action: String,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    subtasks: Option<Vec<Declaration>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CompleteTakeoverRequest {
    pub slice_id: String,
    pub action: String,
    pub summary: String,
    #[serde(default)]
    pub checks: Option<Vec<Value>>,
}

pub(crate) fn parse_complete_takeover(
    args: &Value,
) -> std::result::Result<CompleteTakeoverRequest, &'static str> {
    if !args.is_object() {
        return Err("invalid");
    }
    let req: CompleteTakeoverRequest =
        serde_json::from_value(args.clone()).map_err(|_| "invalid")?;
    if req.action != "complete_takeover"
        || req.slice_id.trim().is_empty()
        || req.summary.trim().is_empty()
        || req.summary.len() > 4096
    {
        return Err("invalid");
    }
    if let Some(checks) = &req.checks {
        let raw = serde_json::to_string(checks).map_err(|_| "invalid")?;
        if raw.len() > 16 * 1024 {
            return Err("invalid");
        }
    }
    Ok(req)
}

pub(crate) fn manage(
    tx: &Transaction<'_>,
    mission: &str,
    build: &str,
    args: &Value,
) -> Result<Value> {
    if !args.is_object() {
        return Ok(json!({"error":"invalid"}));
    }
    let Ok(request) = serde_json::from_value::<Request>(args.clone()) else {
        return Ok(json!({"error":"invalid"}));
    };
    if !matches!(
        request.action.as_str(),
        "retry" | "cancel" | "split" | "take_over"
    ) || request
        .reason
        .as_ref()
        .is_some_and(|s| s.trim().is_empty() || s.len() > 1024)
        || (request.action == "take_over" && request.reason.is_none())
        || (request.action == "split") != request.subtasks.is_some()
        || (request.action != "split" && args.get("subtasks").is_some())
        || request
            .subtasks
            .as_ref()
            .is_some_and(|s| serde_json::to_value(s).ok().as_ref() != args.get("subtasks"))
    {
        return Ok(json!({"error":"invalid"}));
    }
    let Some(round) = tx
        .query_row(
            "SELECT l.round FROM lifecycle_state l
         JOIN build_authorizations b USING(build_id)
         JOIN mission_delivery_gate g USING(build_id,mission_id)
         WHERE b.mission_id=? AND b.build_id=? AND b.state='ready'
           AND b.revision=g.spec_revision AND b.revision=g.approved_revision
           AND l.phase='build' AND l.resume_required=0",
            params![mission, build],
            |r| r.get::<_, u32>(0),
        )
        .optional()?
    else {
        return Ok(json!({"error":"stale"}));
    };
    let Lookup::Found(snapshot) = store::lookup(tx, mission)? else {
        return Ok(json!({"error":"stale"}));
    };
    if !installed(tx)? || snapshot.build_id != build || snapshot.graph_state != "ready" {
        return Ok(json!({"error":"stale"}));
    }
    if super::adjustment::pending(tx, build)? {
        return Ok(json!({"error":"blocked","reason":"leader_adjustment_pending"}));
    }
    let id = &request.slice_id;
    let Some(slice) = snapshot
        .slices
        .iter()
        .find(|s| &s.declaration.id == id && !s.retired)
    else {
        return Ok(json!({"error":"stale"}));
    };
    let merged = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM lifecycle_merged_projects WHERE build_id=? AND project_id=?)",
        params![build, slice.declaration.project_id],
        |r| r.get::<_, bool>(0),
    )?;
    let observed = observe(tx, build, slice)?;
    if merged || observed.integrated || observed.integration {
        return Ok(json!({"error":"blocked","reason":"result_integrated_or_unsettled"}));
    }
    match request.action.as_str() {
        "retry" => retry(tx, build, slice, observed),
        "cancel" => cancel(tx, build, round, &snapshot, id),
        "split" => split(
            tx,
            build,
            round,
            &snapshot,
            slice,
            observed,
            request.subtasks.unwrap_or_default(),
        ),
        "take_over" => take_over(
            tx,
            build,
            slice,
            observed,
            request.reason.as_deref().unwrap_or(""),
        ),
        _ => Ok(json!({"error":"invalid"})),
    }
}

fn take_over(
    tx: &Transaction<'_>,
    build: &str,
    slice: &Published,
    o: Observed,
    reason: &str,
) -> Result<Value> {
    if !takeovers_installed(tx)? {
        return Ok(json!({"error":"stale"}));
    }
    let existing: Option<String> = tx
        .query_row(
            "SELECT state FROM work_slice_takeovers WHERE build_id=? AND slice_id=?",
            params![build, slice.declaration.id],
            |r| r.get(0),
        )
        .optional()?;
    if existing.is_some() {
        return Ok(json!({"error":"blocked","reason":"takeover_already_recorded"}));
    }
    let stopped_worker = matches!(
        o.state.as_deref(),
        Some("failed" | "cancelled" | "interrupted" | "paused")
    ) || (o.state.as_deref() == Some("needs_attention") && o.safe);
    if o.unsettled() || o.intent.is_some() || !stopped_worker {
        return Ok(json!({"error":"blocked","reason":"worker_not_stopped_for_takeover"}));
    }
    let Some(attempt_id) = o.attempt else {
        return Ok(json!({"error":"blocked","reason":"no_worker_attempt"}));
    };
    let Some(prior_version) = o.version else {
        return Err(Error::InvalidQuery);
    };
    let Some(attempt) = &slice.attempt else {
        return Ok(json!({"error":"blocked","reason":"no_worker_attempt"}));
    };
    let Some(directory_id) = attempt.directory_id.as_deref() else {
        return Ok(json!({"error":"blocked","reason":"worktree_unavailable"}));
    };
    if directory_id == "unreserved" || attempt.path.is_empty() {
        return Ok(json!({"error":"blocked","reason":"worktree_unavailable"}));
    }
    let fenced_version = prior_version.checked_add(1).ok_or(Error::InvalidQuery)?;
    if tx.execute(
        "UPDATE lifecycle_worker_attempts
            SET state='cancelled', version=?, error_code='leader_takeover'
          WHERE attempt_id=? AND build_id=? AND slice_id=? AND project_id=? AND version=?",
        params![
            fenced_version,
            attempt_id,
            build,
            slice.declaration.id,
            slice.declaration.project_id,
            prior_version
        ],
    )? != 1
    {
        return Err(Error::InvalidQuery);
    }
    tx.execute(
        "UPDATE worker_control SET intent=NULL, safe=0 WHERE attempt_id=?",
        [&attempt_id],
    )?;
    tx.execute(
        "INSERT INTO work_slice_takeovers
            (build_id, slice_id, project_id, attempt_id, prior_version, fenced_version, owner_kind, reason, state)
         VALUES (?, ?, ?, ?, ?, ?, 'leader', ?, 'active')",
        params![
            build,
            slice.declaration.id,
            slice.declaration.project_id,
            attempt_id,
            prior_version,
            fenced_version,
            reason
        ],
    )?;
    Ok(json!({
        "taken_over": true,
        "slice_id": slice.declaration.id,
        "project_id": slice.declaration.project_id,
        "project": format!("slice:{}", slice.declaration.id),
        "attempt_id": attempt_id,
        "branch": attempt.branch,
        "base_commit": attempt.base_commit,
        "prior_version": prior_version,
        "fenced_version": fenced_version,
        "owner_kind": "leader",
    }))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn complete_takeover(
    tx: &Transaction<'_>,
    mission: &str,
    build: &str,
    slice_id: &str,
    result_commit: &str,
    summary: &str,
    checks: Option<&[Value]>,
    expected_fenced_version: u64,
) -> Result<Value> {
    if !takeovers_installed(tx)?
        || summary.trim().is_empty()
        || summary.len() > 4096
        || !crate::builds::git::oid(result_commit)
    {
        return Ok(json!({"error":"invalid"}));
    }
    let checks_json = match checks {
        Some(list) => {
            let raw = serde_json::to_string(list).map_err(|_| Error::InvalidQuery)?;
            if raw.len() > 16 * 1024 {
                return Ok(json!({"error":"invalid"}));
            }
            Some(raw)
        }
        None => None,
    };
    let active_build: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM lifecycle_state l
         JOIN build_authorizations b USING(build_id)
         JOIN mission_delivery_gate g USING(build_id,mission_id)
         WHERE b.mission_id=? AND b.build_id=? AND b.state='ready'
           AND b.revision=g.spec_revision AND b.revision=g.approved_revision
           AND l.phase='build' AND l.resume_required=0)",
        params![mission, build],
        |r| r.get(0),
    )?;
    if !active_build {
        return Ok(json!({"error":"stale"}));
    }
    let Lookup::Found(snapshot) = store::lookup(tx, mission)? else {
        return Ok(json!({"error":"stale"}));
    };
    if !installed(tx)? || snapshot.build_id != build || snapshot.graph_state != "ready" {
        return Ok(json!({"error":"stale"}));
    }
    if super::adjustment::pending(tx, build)? {
        return Ok(json!({"error":"blocked","reason":"leader_adjustment_pending"}));
    }
    let Some(slice) = snapshot
        .slices
        .iter()
        .find(|s| s.declaration.id == slice_id && !s.retired)
    else {
        return Ok(json!({"error":"stale"}));
    };
    let merged: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM lifecycle_merged_projects WHERE build_id=? AND project_id=?)",
        params![build, slice.declaration.project_id],
        |r| r.get(0),
    )?;
    let observed = observe(tx, build, slice)?;
    if merged || observed.integrated || observed.integration || observed.unsettled() {
        return Ok(json!({"error":"blocked","reason":"result_integrated_or_unsettled"}));
    }
    let Some(target) = active_takeover(tx, build, slice_id)? else {
        return Ok(json!({"error":"blocked","reason":"no_active_takeover"}));
    };
    if target.fenced_version != expected_fenced_version
        || observed.attempt.as_deref() != Some(target.attempt_id.as_str())
        || observed.version != Some(expected_fenced_version)
    {
        return Ok(json!({"error":"stale"}));
    }
    let next_version = expected_fenced_version
        .checked_add(1)
        .ok_or(Error::InvalidQuery)?;
    tx.execute(
        "INSERT INTO lifecycle_completed_attempts(attempt_id, result_commit) VALUES(?, ?)",
        params![target.attempt_id, result_commit],
    )?;
    if tx.execute(
        "UPDATE lifecycle_worker_attempts
            SET state='completed', error_code=NULL, version=?
          WHERE attempt_id=? AND build_id=? AND slice_id=? AND project_id=? AND version=?",
        params![
            next_version,
            target.attempt_id,
            build,
            slice_id,
            target.project_id,
            expected_fenced_version
        ],
    )? != 1
    {
        return Err(Error::InvalidQuery);
    }
    if tx.execute(
        "UPDATE work_slice_takeovers
            SET state='completed', summary=?, checks_json=?, result_commit=?
          WHERE build_id=? AND slice_id=? AND attempt_id=? AND state='active'",
        params![
            summary,
            checks_json,
            result_commit,
            build,
            slice_id,
            target.attempt_id
        ],
    )? != 1
    {
        return Err(Error::InvalidQuery);
    }
    Ok(json!({
        "completed": true,
        "slice_id": slice_id,
        "project_id": target.project_id,
        "attempt_id": target.attempt_id,
        "result_commit": result_commit,
        "owner_kind": "leader",
        "integration_queued": true,
    }))
}

fn retry(tx: &Transaction<'_>, build: &str, slice: &Published, o: Observed) -> Result<Value> {
    if has_active_takeover(tx, build, &slice.declaration.id)? {
        return Ok(json!({"error":"blocked","reason":"leader_takeover_active"}));
    }
    if o.unsettled()
        || o.intent.is_some()
        || !matches!(
            o.state.as_deref(),
            Some("cancelled" | "failed" | "needs_attention")
        )
    {
        return Ok(json!({"error":"blocked","reason":"attempt_not_retryable"}));
    }
    let mut unmet = Vec::new();
    for dep in &slice.declaration.depends_on {
        if !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM lifecycle_integrations
             JOIN lifecycle_current_workers USING(attempt_id,build_id,slice_id,project_id)
             JOIN lifecycle_worker_attempts USING(attempt_id,build_id,slice_id,project_id)
             WHERE build_id=? AND slice_id=? AND state='completed')",
            params![build, dep],
            |r| r.get::<_, bool>(0),
        )? {
            unmet.push(dep);
        }
    }
    if !unmet.is_empty() {
        return Ok(json!({"error":"blocked","reason":"unmet_prerequisites","slice_ids":unmet}));
    }
    let id = o.attempt.ok_or(Error::InvalidQuery)?;
    if tx.execute(
        "UPDATE worker_control SET intent='retry' WHERE attempt_id=? AND intent IS NULL",
        [&id],
    )? != 1
    {
        return Err(Error::InvalidQuery);
    }
    Ok(json!({"queued":true,"slice_id":slice.declaration.id,"attempt_id":id}))
}

fn cancel(
    tx: &Transaction<'_>,
    build: &str,
    round: u32,
    snapshot: &Snapshot,
    id: &str,
) -> Result<Value> {
    let affected = descendants(snapshot, id);
    let mut changes = Vec::new();
    let mut pending = Vec::new();
    // Validate the entire branch before touching any intent or graph row.
    for s in snapshot
        .slices
        .iter()
        .filter(|s| affected.contains(&s.declaration.id))
    {
        let o = observe(tx, build, s)?;
        if o.integrated
            || o.integration
            || (!o.live() && (o.unreaped || o.uncertain))
            || (o.attempt.is_none() && s.attempt.is_some() && s.state != "needs_attention")
        {
            return Ok(
                json!({"error":"blocked","reason":"unsettled_slice","slice_id":s.declaration.id}),
            );
        }
        if o.live() {
            pending.push(s.declaration.id.clone());
        }
        changes.push((s, o));
    }
    for (s, o) in changes {
        if let Some(attempt) = &o.attempt {
            if o.live() {
                tx.execute(
                    "UPDATE worker_control SET intent='cancel' WHERE attempt_id=?",
                    [attempt],
                )?;
                tx.execute(
                    "UPDATE lifecycle_worker_attempts SET state='pausing' WHERE attempt_id=?",
                    [attempt],
                )?;
            } else {
                tx.execute(
                    "UPDATE worker_control SET intent=NULL WHERE attempt_id=?",
                    [attempt],
                )?;
                // Retain terminal history and change only an actually open attempt.
                tx.execute(
                    "UPDATE lifecycle_worker_attempts SET state='cancelled',
                       version=version+1,error_code='user_cancelled' WHERE attempt_id=?
                       AND state IN ('prepared','paused','interrupted','waiting_permission')",
                    [attempt],
                )?;
            }
        }
        if takeovers_installed(tx)? {
            tx.execute(
                "UPDATE work_slice_takeovers SET state='cancelled' WHERE build_id=? AND slice_id=? AND state='active'",
                params![build, s.declaration.id],
            )?;
        }
        tx.execute(
            "INSERT INTO toolkit_slice_changes(build_id,slice_id,action,round)
             VALUES(?,?,'cancel',?)",
            params![build, s.declaration.id, round],
        )?;
    }
    Ok(json!({"affected_slice_ids":affected,"awaiting_worker_stop":pending}))
}

fn split(
    tx: &Transaction<'_>,
    build: &str,
    round: u32,
    snapshot: &Snapshot,
    slice: &Published,
    o: Observed,
    proposed: Vec<Declaration>,
) -> Result<Value> {
    if has_active_takeover(tx, build, &slice.declaration.id)? {
        return Ok(json!({"error":"blocked","reason":"leader_takeover_active"}));
    }
    if o.unsettled()
        || o.intent.is_some()
        || (slice.attempt.is_some()
            && !matches!(o.state.as_deref(), Some("failed" | "cancelled") | None)
            && !(o.state.as_deref() == Some("needs_attention") && o.safe))
        || (slice.attempt.is_some() && o.attempt.is_none() && slice.state != "needs_attention")
    {
        return Ok(json!({"error":"blocked","reason":"attempt_not_settled"}));
    }
    let id = &slice.declaration.id;
    let impacted = descendants(snapshot, id);
    for other in snapshot
        .slices
        .iter()
        .filter(|s| &s.declaration.id != id && impacted.contains(&s.declaration.id))
    {
        // No retargeting an already launched, completed or uncertain dependent.
        if other.attempt.is_some() {
            return Ok(
                json!({"error":"blocked","reason":"dependent_already_reserved","slice_id":other.declaration.id}),
            );
        }
    }
    let mut graph = snapshot
        .slices
        .iter()
        .map(Published::slice)
        .collect::<Vec<_>>();
    let mut retired = snapshot
        .slices
        .iter()
        .filter(|s| s.retired)
        .map(|s| s.declaration.id.clone())
        .collect::<BTreeSet<_>>();
    let raw = serde_json::to_string(&proposed).map_err(|_| Error::InvalidQuery)?;
    if raw.len() > 32 * 1024
        || split_graph(&mut graph, &mut retired, id, proposed.clone()).is_none()
    {
        return Ok(json!({"error":"invalid","reason":"invalid_replacement_graph"}));
    }
    tx.execute(
        "INSERT INTO toolkit_slice_changes(build_id,slice_id,action,round,replacements)
         VALUES(?,?,'split',?,?)",
        params![build, id, round, raw],
    )?;
    Ok(json!({"replaced_slice_id":id,"replacement_slice_ids":
        proposed.iter().map(|s| &s.id).collect::<Vec<_>>() }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::TransactionBehavior;
    use uuid::Uuid;

    struct Fixture {
        db: Connection,
        mission: String,
        build: String,
        project: String,
    }

    impl Fixture {
        fn new() -> Self {
            let db = Connection::open_in_memory().unwrap();
            db.execute_batch(concat!(
                "PRAGMA foreign_keys=ON;
                 CREATE TABLE mission_approvals(sequence INTEGER PRIMARY KEY, mission_id TEXT UNIQUE);",
                include_str!("../../../sql/migrations/005-delivery-gate.sql"),
                include_str!("../../../sql/migrations/007-build.sql"),
                include_str!("../../../sql/migrations/008-work-slices.sql"),
                include_str!("../../../sql/migrations/010a-lifecycle.sql"),
                include_str!("../../../sql/migrations/010b-workers.sql"),
                include_str!("../../../sql/migrations/010c-integration.sql"),
                "CREATE TABLE toolkit_slice_changes (
                      build_id TEXT NOT NULL, slice_id TEXT NOT NULL,
                      action TEXT NOT NULL, round INTEGER NOT NULL, replacements TEXT,
                      PRIMARY KEY(build_id,slice_id));",
                include_str!("../../../sql/migrations/startup-work-slice-takeovers.sql"),
            )).unwrap();
            let mission = Uuid::new_v4().to_string();
            let build = Uuid::new_v4().to_string();
            let project = Uuid::new_v4().to_string();
            db.execute(
                "INSERT INTO mission_approvals(mission_id) VALUES(?)",
                [&mission],
            )
            .unwrap();
            db.execute(
                "INSERT INTO mission_delivery_gate VALUES(?,1,1,?)",
                params![mission, build],
            )
            .unwrap();
            db.execute(
                "INSERT INTO build_authorizations VALUES(?,?,1,'{}','ready',NULL)",
                params![build, mission],
            )
            .unwrap();
            db.execute(
                "INSERT INTO build_members VALUES(?,?,'refs/heads/main',?,'m','{}',
                'directory','/unused','ready',NULL)",
                params![build, project, "a".repeat(40)],
            )
            .unwrap();
            let graph = json!({"slices":[
                Self::decl(&project,"a",&[]),
                Self::decl(&project,"b",&["a"]),
                Self::decl(&project,"c",&["b"]),
                Self::decl(&project,"d",&[]),
            ]});
            db.execute(
                "INSERT INTO slice_generations VALUES(?,'generation','ready',NULL,?)",
                params![build, graph.to_string()],
            )
            .unwrap();
            db.execute(
                "INSERT INTO lifecycle_state(build_id,phase,round,version)
                VALUES(?,'build',1,1)",
                [&build],
            )
            .unwrap();
            Self {
                db,
                mission,
                build,
                project,
            }
        }

        fn decl(project: &str, id: &str, deps: &[&str]) -> Value {
            json!({"id":id,"project_id":project,"title":format!("Work {id}"),
                "objective":format!("Complete {id}"),"depends_on":deps})
        }

        fn reserve(&self, slice: &str, state: &str) -> String {
            let attempt = Uuid::new_v4().to_string();
            let branch = format!("sakti/w/{}/{}", self.mission, attempt);
            let path = format!("/unused/{attempt}");
            let tip = "a".repeat(40);
            self.db
                .execute(
                    "INSERT INTO slice_attempts VALUES(?,?,?,?,?,?,?,'directory','prepared',NULL)",
                    params![self.build, slice, self.project, attempt, tip, branch, path],
                )
                .unwrap();
            self.db
                .execute(
                    "INSERT INTO lifecycle_worker_attempts VALUES(?,?,?,?,?,?,?,'directory',?,
                   1,'full_access',NULL)",
                    params![
                        attempt,
                        self.build,
                        slice,
                        self.project,
                        tip,
                        branch,
                        path,
                        state
                    ],
                )
                .unwrap();
            self.db
                .execute(
                    "INSERT INTO lifecycle_current_workers VALUES(?,?,?,?)",
                    params![self.build, slice, self.project, attempt],
                )
                .unwrap();
            self.db
                .execute(
                    "INSERT INTO worker_control(attempt_id,selection_json) VALUES(?,'{}')",
                    [&attempt],
                )
                .unwrap();
            attempt
        }

        fn call(&mut self, args: Value) -> Value {
            let tx = self
                .db
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .unwrap();
            let result = manage(&tx, &self.mission, &self.build, &args).unwrap();
            tx.commit().unwrap();
            result
        }

        fn snapshot(&self) -> Snapshot {
            let Lookup::Found(snapshot) = store::lookup(&self.db, &self.mission).unwrap() else {
                panic!("missing graph")
            };
            snapshot
        }
    }

    #[test]
    fn leader_slice_retry_checks_dependencies_and_preserves_attempt() {
        let mut f = Fixture::new();
        let attempt = f.reserve("b", "failed");
        let result = f.call(json!({"slice_id":"b","action":"retry"}));
        assert_eq!(result["reason"], "unmet_prerequisites");
        assert_eq!(result["slice_ids"], json!(["a"]));
        let intent =
            f.db.query_row(
                "SELECT intent FROM worker_control WHERE attempt_id=?",
                [&attempt],
                |r| r.get::<_, Option<String>>(0),
            )
            .unwrap();
        assert!(intent.is_none());
    }

    #[test]
    fn leader_slice_cancel_waits_for_reap_and_blocks_concurrent_integration() {
        let mut f = Fixture::new();
        let a = f.reserve("a", "running");
        let c = f.reserve("c", "completed");
        f.db.execute(
            "INSERT INTO worker_runs(operation_id,attempt_id,generation,dispatch)
             VALUES('run',?,1,'dispatched')",
            [&a],
        )
        .unwrap();
        f.db.execute(
            "INSERT INTO lifecycle_completed_attempts VALUES(?,?)",
            params![c, "b".repeat(40)],
        )
        .unwrap();
        f.db.execute("INSERT INTO wi_operations(operation_id,build_id,slice_id,project_id,attempt_id,evidence,state)
             VALUES('integrate',?,'c',?,?,'{}','checking')", params![f.build,f.project,c]).unwrap();
        let request = json!({"slice_id":"a","action":"cancel"});
        assert_eq!(f.call(request.clone())["reason"], "unsettled_slice");
        assert!(retired_ids(&f.db, &f.build).unwrap().is_empty());
        // A different DB snapshot in which this completion never happened.
        f.db.execute(
            "DELETE FROM wi_operations WHERE operation_id='integrate'",
            [],
        )
        .unwrap();
        f.db.execute(
            "DELETE FROM lifecycle_completed_attempts WHERE attempt_id=?",
            [&c],
        )
        .unwrap();
        f.db.execute(
            "UPDATE lifecycle_worker_attempts SET state='failed' WHERE attempt_id=?",
            [&c],
        )
        .unwrap();
        let result = f.call(request);
        assert_eq!(result["affected_slice_ids"], json!(["a", "b", "c"]));
        assert_eq!(result["awaiting_worker_stop"], json!(["a"]));
        let snapshot = f.snapshot();
        let a_item = snapshot
            .slices
            .iter()
            .find(|s| s.declaration.id == "a")
            .unwrap();
        assert_eq!(retired_settled(&f.db, &f.build, a_item).unwrap(), None);
        assert!(
            !snapshot
                .slices
                .iter()
                .find(|s| s.declaration.id == "d")
                .unwrap()
                .retired
        );
        f.db.execute(
            "UPDATE worker_runs SET reaped=1 WHERE operation_id='run'",
            [],
        )
        .unwrap();
        f.db.execute(
            "UPDATE worker_control SET intent=NULL WHERE attempt_id=?",
            [&a],
        )
        .unwrap();
        f.db.execute(
            "UPDATE lifecycle_worker_attempts SET state='cancelled' WHERE attempt_id=?",
            [&a],
        )
        .unwrap();
        assert_eq!(
            retired_settled(&f.db, &f.build, a_item).unwrap(),
            Some(true)
        );
    }

    #[test]
    fn leader_slice_split_rewires_both_edges_preserves_history_and_replays_next_round() {
        let mut f = Fixture::new();
        let a = f.reserve("a", "completed");
        f.db.execute(
            "INSERT INTO lifecycle_completed_attempts VALUES(?,?)",
            params![a, "b".repeat(40)],
        )
        .unwrap();
        f.db.execute(
            "INSERT INTO lifecycle_integrations VALUES(?,'a',?,?,?,?)",
            params![f.build, f.project, a, "a".repeat(40), "b".repeat(40)],
        )
        .unwrap();
        let b = f.reserve("b", "failed");
        let cyclic = json!({"slice_id":"b","action":"split","subtasks":[
            Fixture::decl(&f.project,"x",&["y"]),
            Fixture::decl(&f.project,"y",&["x"]),
        ]});
        assert_eq!(f.call(cyclic)["reason"], "invalid_replacement_graph");
        assert!(retired_ids(&f.db, &f.build).unwrap().is_empty());
        let split = json!({"slice_id":"b","action":"split","subtasks":[
            Fixture::decl(&f.project,"x",&[]),
            Fixture::decl(&f.project,"y",&["x"]),
        ]});
        let result = f.call(split);
        assert_eq!(result["replacement_slice_ids"], json!(["x", "y"]));
        let repair = json!([Fixture::decl(&f.project, "later", &["x", "c"])]);
        f.db.execute(
            "UPDATE lifecycle_state SET round=2 WHERE build_id=?",
            [&f.build],
        )
        .unwrap();
        f.db.execute(
            "INSERT INTO lifecycle_rework VALUES(?,2,?)",
            params![f.build, repair.to_string()],
        )
        .unwrap();
        let snap = f.snapshot();
        let item = |id: &str| snap.slices.iter().find(|s| s.declaration.id == id).unwrap();
        assert_eq!(item("x").declaration.depends_on, ["a"]);
        assert_eq!(item("y").declaration.depends_on, ["x", "a"]);
        assert_eq!(item("c").declaration.depends_on, ["x", "y"]);
        assert_eq!(item("later").declaration.depends_on, ["x", "c"]);
        assert_eq!(item("a").attempt.as_ref().unwrap().attempt_id, a);
        assert!(item("b").retired);
        assert_eq!(item("b").attempt.as_ref().unwrap().attempt_id, b);
        assert!(!item("d").retired);
    }

    #[test]
    fn leader_takeover_fences_worker_blocks_retry_and_completes_for_integration() {
        let mut f = Fixture::new();
        let a = f.reserve("a", "running");
        // Cannot steal an actively running Worker.
        let denied = f.call(json!({
            "slice_id": "a",
            "action": "take_over",
            "reason": "Want to take over while running"
        }));
        assert_eq!(denied["error"], "blocked");
        assert_eq!(denied["reason"], "worker_not_stopped_for_takeover");

        // Once the Worker fails and stops cleanly, Leader may take over.
        f.db.execute(
            "UPDATE lifecycle_worker_attempts SET state='failed', error_code='protocol_error' WHERE attempt_id=?",
            [&a],
        )
        .unwrap();
        let taken = f.call(json!({
            "slice_id": "a",
            "action": "take_over",
            "reason": "Worker failed after partial progress; finishing small remainder"
        }));
        assert_eq!(taken["taken_over"], true);
        assert_eq!(taken["slice_id"], "a");
        assert_eq!(taken["project"], "slice:a");
        assert_eq!(taken["attempt_id"], a);
        assert_eq!(taken["owner_kind"], "leader");
        assert_eq!(taken["prior_version"], 1);
        assert_eq!(taken["fenced_version"], 2);

        // Prior Worker attempt is now fenced at version 2 with state='cancelled'.
        let (state, version, err): (String, u64, Option<String>) = f
            .db
            .query_row(
                "SELECT state, version, error_code FROM lifecycle_worker_attempts WHERE attempt_id=?",
                [&a],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(state, "cancelled");
        assert_eq!(version, 2);
        assert_eq!(err.as_deref(), Some("leader_takeover"));

        // Retry and split are blocked while takeover is active.
        assert_eq!(
            f.call(json!({"slice_id":"a","action":"retry"}))["reason"],
            "leader_takeover_active"
        );
        assert_eq!(
            f.call(json!({
                "slice_id":"a",
                "action":"split",
                "subtasks":[Fixture::decl(&f.project,"a1",&[])]
            }))["reason"],
            "leader_takeover_active"
        );

        // orchestration.status surfaces owner_kind='leader' and active takeover details.
        let tx =
            f.db.transaction_with_behavior(TransactionBehavior::Immediate)
                .unwrap();
        let st = status(&tx, &f.mission, &f.build).unwrap();
        let slice_a = st["slices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == "a")
            .unwrap();
        assert_eq!(slice_a["owner_kind"], "leader");
        assert_eq!(slice_a["takeover"]["state"], "active");
        assert_eq!(slice_a["takeover"]["project"], "slice:a");
        tx.commit().unwrap();

        // Stale fenced version cannot complete takeover.
        let commit = "c".repeat(40);
        {
            let tx =
                f.db.transaction_with_behavior(TransactionBehavior::Immediate)
                    .unwrap();
            let stale = complete_takeover(
                &tx,
                &f.mission,
                &f.build,
                "a",
                &commit,
                "Finished slice",
                None,
                1,
            )
            .unwrap();
            assert_eq!(stale["error"], "stale");
        }

        // Exact fenced version completes takeover and feeds lifecycle_completed_attempts.
        {
            let tx =
                f.db.transaction_with_behavior(TransactionBehavior::Immediate)
                    .unwrap();
            let done = complete_takeover(
                &tx,
                &f.mission,
                &f.build,
                "a",
                &commit,
                "Finished remaining edit and ran tests",
                Some(&[json!({"command":"cargo test","exit_code":0})]),
                2,
            )
            .unwrap();
            assert_eq!(done["completed"], true);
            assert_eq!(done["result_commit"], commit);
            assert_eq!(done["integration_queued"], true);
            tx.commit().unwrap();
        }
        let (final_state, final_version, recorded_commit): (String, u64, String) =
            f.db.query_row(
                "SELECT a.state, a.version, c.result_commit
                   FROM lifecycle_worker_attempts a
                   JOIN lifecycle_completed_attempts c USING(attempt_id)
                  WHERE a.attempt_id=?",
                [&a],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(final_state, "completed");
        assert_eq!(final_version, 3);
        assert_eq!(recorded_commit, commit);
        assert!(active_takeovers(&f.db, &f.build).unwrap().is_empty());
    }
}
