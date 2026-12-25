//! Build Leader authority over the current graph, inside the tool receipt's
//! IMMEDIATE transaction. The accepted baseline and repair-round rows are immutable.
use std::{collections::BTreeSet, path::PathBuf};

use reylo::sqlx::{self, SqliteConnection};
use sakti_scheduler::{Mission, SliceState, schedule};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    graph::{Declaration, Graph},
    store::{self, Lookup, Published, Snapshot},
};

type Retired = BTreeSet<String>;

const CHANGES_INSTALLED: &str = "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='toolkit_slice_changes')";
const ROUND_CHANGES: &str = "SELECT slice_id,action,replacements FROM toolkit_slice_changes
     WHERE build_id=? AND round=? ORDER BY rowid";
const TAKEOVERS_INSTALLED: &str = "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table'
         AND name='work_slice_takeovers')";
const ACTIVE_TAKEOVERS_QUERY: &str =
    "SELECT t.slice_id, t.project_id, t.attempt_id, a.path, a.directory_id, t.fenced_version
         FROM work_slice_takeovers t
         JOIN lifecycle_worker_attempts a
           ON a.attempt_id = t.attempt_id
          AND a.build_id = t.build_id
          AND a.slice_id = t.slice_id
          AND a.project_id = t.project_id
         WHERE t.build_id = ? AND t.state = 'active'
         ORDER BY t.slice_id";
const ACTIVE_TAKEOVER_QUERY: &str =
    "SELECT t.slice_id, t.project_id, t.attempt_id, a.path, a.directory_id, t.fenced_version
         FROM work_slice_takeovers t
         JOIN lifecycle_worker_attempts a
           ON a.attempt_id = t.attempt_id
          AND a.build_id = t.build_id
          AND a.slice_id = t.slice_id
          AND a.project_id = t.project_id
         WHERE t.build_id = ? AND t.slice_id = ? AND t.state = 'active'";
const HAS_ACTIVE_TAKEOVER_QUERY: &str = "SELECT EXISTS(SELECT 1 FROM work_slice_takeovers WHERE build_id=? AND slice_id=? AND state='active')";
const TAKEOVER_VIEW_QUERY: &str =
    "SELECT owner_kind, state, reason, attempt_id, prior_version, fenced_version, summary, result_commit
         FROM work_slice_takeovers WHERE build_id=? AND slice_id=?";
const RETIRED_IDS_QUERY: &str = "SELECT slice_id FROM toolkit_slice_changes WHERE build_id=?";
const OBSERVE_WORKER_QUERY: &str = "SELECT a.attempt_id,a.state,a.version,c.intent,c.safe
         FROM lifecycle_current_workers w
         JOIN lifecycle_worker_attempts a USING(attempt_id,build_id,slice_id,project_id)
         JOIN worker_control c USING(attempt_id)
         WHERE w.build_id=? AND w.slice_id=? AND w.project_id=?";
const OBSERVE_FLAGS_QUERY: &str =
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
                        AND a.error_code IN ('reap_unconfirmed','dispatch_uncertain'))";
const STATUS_GATE_QUERY: &str =
    "SELECT phase,round,version,resume_required,blocker FROM lifecycle_state WHERE build_id=?";
const MANAGE_ROUND_QUERY: &str = "SELECT l.round FROM lifecycle_state l
         JOIN build_authorizations b USING(build_id)
         JOIN mission_delivery_gate g USING(build_id,mission_id)
         WHERE b.mission_id=? AND b.build_id=? AND b.state='ready'
           AND b.revision=g.spec_revision AND b.revision=g.approved_revision
           AND l.phase='build' AND l.resume_required=0";
const ACTIVE_BUILD_QUERY: &str = "SELECT EXISTS(SELECT 1 FROM lifecycle_state l
         JOIN build_authorizations b USING(build_id)
         JOIN mission_delivery_gate g USING(build_id,mission_id)
         WHERE b.mission_id=? AND b.build_id=? AND b.state='ready'
           AND b.revision=g.spec_revision AND b.revision=g.approved_revision
           AND l.phase='build' AND l.resume_required=0)";
const MERGED_PROJECT_QUERY: &str =
    "SELECT EXISTS(SELECT 1 FROM lifecycle_merged_projects WHERE build_id=? AND project_id=?)";
const DEPENDENCY_INTEGRATED_QUERY: &str = "SELECT EXISTS(SELECT 1 FROM lifecycle_integrations
             JOIN lifecycle_current_workers USING(attempt_id,build_id,slice_id,project_id)
             JOIN lifecycle_worker_attempts USING(attempt_id,build_id,slice_id,project_id)
             WHERE build_id=? AND slice_id=? AND state='completed')";

#[allow(dead_code, reason = "Retained for future callers")]
pub(super) async fn installed_sqlx(db: &mut SqliteConnection) -> sqlx::Result<bool> {
    sqlx::query_scalar::<_, bool>(CHANGES_INSTALLED)
        .fetch_one(&mut *db)
        .await
}

pub(crate) async fn takeovers_installed_sqlx(db: &mut SqliteConnection) -> sqlx::Result<bool> {
    sqlx::query_scalar::<_, bool>(TAKEOVERS_INSTALLED)
        .fetch_one(&mut *db)
        .await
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

fn to_u64(v: i64) -> sqlx::Result<u64> {
    u64::try_from(v).map_err(|_| store::invalid_query())
}

fn to_i64(v: u64) -> sqlx::Result<i64> {
    i64::try_from(v).map_err(|_| store::invalid_query())
}

fn takeover_from_row(
    (slice_id, project_id, attempt_id, path, directory_id, fenced_version): (
        String,
        String,
        String,
        String,
        String,
        i64,
    ),
) -> sqlx::Result<TakeoverTarget> {
    Ok(TakeoverTarget {
        slice_id,
        project_id,
        attempt_id,
        path: PathBuf::from(path),
        directory_id,
        fenced_version: to_u64(fenced_version)?,
    })
}

#[allow(dead_code, reason = "Retained for future callers")]
pub(crate) async fn active_takeovers_sqlx(
    db: &mut SqliteConnection,
    build: &str,
) -> sqlx::Result<Vec<TakeoverTarget>> {
    if !takeovers_installed_sqlx(db).await? {
        return Ok(Vec::new());
    }
    let rows: Vec<(String, String, String, String, String, i64)> =
        sqlx::query_as(ACTIVE_TAKEOVERS_QUERY)
            .bind(build)
            .fetch_all(&mut *db)
            .await?;
    rows.into_iter().map(takeover_from_row).collect()
}

pub(crate) async fn active_takeover_sqlx(
    db: &mut SqliteConnection,
    build: &str,
    slice_id: &str,
) -> sqlx::Result<Option<TakeoverTarget>> {
    if !takeovers_installed_sqlx(db).await? {
        return Ok(None);
    }
    let row: Option<(String, String, String, String, String, i64)> =
        sqlx::query_as(ACTIVE_TAKEOVER_QUERY)
            .bind(build)
            .bind(slice_id)
            .fetch_optional(&mut *db)
            .await?;
    row.map(takeover_from_row).transpose()
}

async fn has_active_takeover_sqlx(
    db: &mut SqliteConnection,
    build: &str,
    slice_id: &str,
) -> sqlx::Result<bool> {
    if !takeovers_installed_sqlx(db).await? {
        return Ok(false);
    }
    sqlx::query_scalar::<_, bool>(HAS_ACTIVE_TAKEOVER_QUERY)
        .bind(build)
        .bind(slice_id)
        .fetch_one(&mut *db)
        .await
}

async fn takeover_view_sqlx(
    db: &mut SqliteConnection,
    build: &str,
    slice_id: &str,
) -> sqlx::Result<Option<Value>> {
    if !takeovers_installed_sqlx(db).await? {
        return Ok(None);
    }
    type TakeoverViewRow = (
        String,
        String,
        String,
        String,
        i64,
        i64,
        Option<String>,
        Option<String>,
    );
    let row: Option<TakeoverViewRow> = sqlx::query_as(TAKEOVER_VIEW_QUERY)
        .bind(build)
        .bind(slice_id)
        .fetch_optional(&mut *db)
        .await?;
    match row {
        Some((
            owner_kind,
            state,
            reason,
            attempt_id,
            prior_version,
            fenced_version,
            summary,
            result_commit,
        )) => Ok(Some(json!({
            "owner_kind": owner_kind,
            "state": state,
            "reason": reason,
            "attempt_id": attempt_id,
            "prior_version": to_u64(prior_version)?,
            "fenced_version": to_u64(fenced_version)?,
            "project": format!("slice:{slice_id}"),
            "summary": summary,
            "result_commit": result_commit,
        }))),
        None => Ok(None),
    }
}

#[allow(dead_code, reason = "Retained for future callers")]
pub(crate) async fn retired_ids_sqlx(
    db: &mut SqliteConnection,
    build: &str,
) -> sqlx::Result<BTreeSet<String>> {
    if !installed_sqlx(db).await? {
        return Ok(BTreeSet::new());
    }
    let ids: Vec<String> = sqlx::query_scalar(RETIRED_IDS_QUERY)
        .bind(build)
        .fetch_all(&mut *db)
        .await?;
    Ok(ids.into_iter().collect())
}

pub(super) async fn apply_round_sqlx(
    db: &mut SqliteConnection,
    build: &str,
    round: u32,
    graph: &mut Graph,
    retired: &mut Retired,
) -> sqlx::Result<()> {
    if !sqlx::query_scalar::<_, bool>(CHANGES_INSTALLED)
        .fetch_one(&mut *db)
        .await?
    {
        return Ok(());
    }
    let changes = sqlx::query_as(ROUND_CHANGES)
        .bind(build)
        .bind(round)
        .fetch_all(db)
        .await?;
    apply_changes(graph, retired, changes)
        .ok_or_else(|| sqlx::Error::Protocol("Invalid Work Slice adjustment".into()))
}

fn apply_changes(
    graph: &mut Graph,
    retired: &mut Retired,
    changes: Vec<(String, String, Option<String>)>,
) -> Option<()> {
    for (id, action, replacements) in changes {
        match (action.as_str(), replacements) {
            ("cancel", None)
                if graph.slices.iter().any(|s| s.id == id) && retired.insert(id.clone()) => {}
            ("split", Some(raw)) if raw.len() <= 32 * 1024 => {
                let split = serde_json::from_str::<Vec<Declaration>>(&raw).ok()?;
                split_graph(&mut graph.slices, retired, &id, split)?;
            }
            _ => return None,
        }
    }
    valid_graph(&graph.slices, retired).then_some(())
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

pub(super) async fn observe_sqlx(
    db: &mut SqliteConnection,
    build: &str,
    slice: &Published,
) -> sqlx::Result<Observed> {
    let row: Option<(String, String, i64, Option<String>, bool)> =
        sqlx::query_as(OBSERVE_WORKER_QUERY)
            .bind(build)
            .bind(&slice.declaration.id)
            .bind(&slice.declaration.project_id)
            .fetch_optional(&mut *db)
            .await?;
    let mut value = match row {
        Some((attempt, state, version, intent, safe)) => Observed {
            attempt: Some(attempt),
            state: Some(state),
            version: Some(to_u64(version)?),
            intent,
            safe,
            ..Observed::default()
        },
        None => Observed::default(),
    };
    if let Some(id) = &value.attempt
        && slice.attempt.as_ref().is_none_or(|a| &a.attempt_id != id)
    {
        return Err(store::invalid_query());
    }
    let (integrated, integration, unreaped, uncertain): (bool, bool, bool, bool) =
        sqlx::query_as(OBSERVE_FLAGS_QUERY)
            .bind(build)
            .bind(&slice.declaration.id)
            .bind(&slice.declaration.project_id)
            .fetch_one(&mut *db)
            .await?;
    value.integrated = integrated;
    value.integration = integration || (value.state.as_deref() == Some("completed") && !integrated);
    value.unreaped = unreaped;
    value.uncertain = uncertain;
    Ok(value)
}

// Verify counts current retired Workers separately from active graph winners.
#[allow(dead_code, reason = "Retained for future callers")]
pub(crate) async fn retired_settled_sqlx(
    db: &mut SqliteConnection,
    build: &str,
    slice: &Published,
) -> sqlx::Result<Option<bool>> {
    let o = observe_sqlx(db, build, slice).await?;
    Ok(retired_settled_from_observed(slice, &o))
}

fn retired_settled_from_observed(slice: &Published, o: &Observed) -> Option<bool> {
    let terminal = matches!(
        o.state.as_deref(),
        None | Some("cancelled" | "failed" | "needs_attention")
    );
    (slice.retired
        && slice.state != "preparing"
        && terminal
        && !o.integrated
        && !o.unsettled()
        && o.intent.is_none())
    .then_some(o.attempt.is_some())
}

#[allow(dead_code, reason = "Retained for future callers")]
pub(crate) async fn status_sqlx(
    tx: &mut SqliteConnection,
    mission: &str,
    build: &str,
) -> sqlx::Result<Value> {
    let Lookup::Found(snapshot) = store::lookup_sqlx(tx, mission).await? else {
        return Ok(json!({"error":"stale"}));
    };
    if snapshot.build_id != build || !store::installed_sqlx(tx).await? {
        return Ok(json!({"error":"stale"}));
    }
    let gate_row: Option<(String, u32, i64, bool, Option<String>)> =
        sqlx::query_as(STATUS_GATE_QUERY)
            .bind(build)
            .fetch_optional(&mut *tx)
            .await?;
    let gate = match gate_row {
        Some((phase, round, version, resume_required, blocker)) => Some(json!({
            "phase": phase,
            "round": round,
            "version": to_u64(version)?,
            "resume_required": resume_required,
            "blocker": blocker,
        })),
        None => None,
    };
    let mut slices = Vec::new();
    for s in &snapshot.slices {
        let observed = observe_sqlx(tx, build, s).await?;
        let takeover = takeover_view_sqlx(tx, build, &s.declaration.id).await?;
        let mut item = serde_json::to_value(s).map_err(|_| store::invalid_query())?;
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

fn validate_manage_request(args: &Value) -> Option<Request> {
    if !args.is_object() {
        return None;
    }
    let request = serde_json::from_value::<Request>(args.clone()).ok()?;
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
        return None;
    }
    Some(request)
}

fn takeover_worker_stopped(o: &Observed) -> bool {
    matches!(
        o.state.as_deref(),
        Some("failed" | "cancelled" | "interrupted" | "paused")
    ) || (o.state.as_deref() == Some("needs_attention") && o.safe)
}

fn retry_allowed(o: &Observed) -> bool {
    !o.unsettled()
        && o.intent.is_none()
        && matches!(
            o.state.as_deref(),
            Some("cancelled" | "failed" | "needs_attention")
        )
}

fn cancel_slice_blocked(s: &Published, o: &Observed) -> bool {
    o.integrated
        || o.integration
        || (!o.live() && (o.unreaped || o.uncertain))
        || (o.attempt.is_none() && s.attempt.is_some() && s.state != "needs_attention")
}

fn split_slice_blocked(s: &Published, o: &Observed) -> bool {
    o.unsettled()
        || o.intent.is_some()
        || (s.attempt.is_some()
            && !matches!(o.state.as_deref(), Some("failed" | "cancelled") | None)
            && !(o.state.as_deref() == Some("needs_attention") && o.safe))
        || (s.attempt.is_some() && o.attempt.is_none() && s.state != "needs_attention")
}

#[allow(dead_code, reason = "Retained for future callers")]
pub(crate) async fn manage_sqlx(
    tx: &mut SqliteConnection,
    mission: &str,
    build: &str,
    args: &Value,
) -> sqlx::Result<Value> {
    let Some(request) = validate_manage_request(args) else {
        return Ok(json!({"error":"invalid"}));
    };
    let Some(round): Option<u32> = sqlx::query_scalar(MANAGE_ROUND_QUERY)
        .bind(mission)
        .bind(build)
        .fetch_optional(&mut *tx)
        .await?
    else {
        return Ok(json!({"error":"stale"}));
    };
    let Lookup::Found(snapshot) = store::lookup_sqlx(tx, mission).await? else {
        return Ok(json!({"error":"stale"}));
    };
    if !installed_sqlx(tx).await? || snapshot.build_id != build || snapshot.graph_state != "ready" {
        return Ok(json!({"error":"stale"}));
    }
    if super::adjustment::pending_sqlx(tx, build).await? {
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
    if matches!(request.action.as_str(), "split" | "take_over")
        && id == "builder"
        && slice.attempt.as_ref().is_some_and(|attempt| {
            attempt.branch == format!("sakti/m/{mission}/{}", slice.declaration.project_id)
        })
    {
        return Ok(json!({"error":"blocked","reason":"resume_or_retry_sequential_builder"}));
    }
    let merged: bool = sqlx::query_scalar(MERGED_PROJECT_QUERY)
        .bind(build)
        .bind(&slice.declaration.project_id)
        .fetch_one(&mut *tx)
        .await?;
    let observed = observe_sqlx(tx, build, slice).await?;
    if merged || observed.integrated || observed.integration {
        return Ok(json!({"error":"blocked","reason":"result_integrated_or_unsettled"}));
    }
    match request.action.as_str() {
        "retry" => retry_sqlx(tx, build, slice, observed).await,
        "cancel" => cancel_sqlx(tx, build, round, &snapshot, id).await,
        "split" => {
            split_sqlx(
                tx,
                build,
                round,
                &snapshot,
                slice,
                observed,
                request.subtasks.unwrap_or_default(),
            )
            .await
        }
        "take_over" => {
            take_over_sqlx(
                tx,
                build,
                slice,
                observed,
                request.reason.as_deref().unwrap_or(""),
            )
            .await
        }
        _ => Ok(json!({"error":"invalid"})),
    }
}

async fn take_over_sqlx(
    tx: &mut SqliteConnection,
    build: &str,
    slice: &Published,
    o: Observed,
    reason: &str,
) -> sqlx::Result<Value> {
    if !takeovers_installed_sqlx(tx).await? {
        return Ok(json!({"error":"stale"}));
    }
    let existing: Option<String> = sqlx::query_scalar(
        "SELECT state FROM work_slice_takeovers WHERE build_id=? AND slice_id=?",
    )
    .bind(build)
    .bind(&slice.declaration.id)
    .fetch_optional(&mut *tx)
    .await?;
    if existing.is_some() {
        return Ok(json!({"error":"blocked","reason":"takeover_already_recorded"}));
    }
    if o.unsettled() || o.intent.is_some() || !takeover_worker_stopped(&o) {
        return Ok(json!({"error":"blocked","reason":"worker_not_stopped_for_takeover"}));
    }
    let Some(attempt_id) = o.attempt else {
        return Ok(json!({"error":"blocked","reason":"no_worker_attempt"}));
    };
    let Some(prior_version) = o.version else {
        return Err(store::invalid_query());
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
    let fenced_version = prior_version
        .checked_add(1)
        .ok_or_else(store::invalid_query)?;
    if sqlx::query(
        "UPDATE lifecycle_worker_attempts
            SET state='cancelled', version=?, error_code='leader_takeover'
          WHERE attempt_id=? AND build_id=? AND slice_id=? AND project_id=? AND version=?",
    )
    .bind(to_i64(fenced_version)?)
    .bind(&attempt_id)
    .bind(build)
    .bind(&slice.declaration.id)
    .bind(&slice.declaration.project_id)
    .bind(to_i64(prior_version)?)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        != 1
    {
        return Err(store::invalid_query());
    }
    sqlx::query("UPDATE worker_control SET intent=NULL, safe=0 WHERE attempt_id=?")
        .bind(&attempt_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO work_slice_takeovers
            (build_id, slice_id, project_id, attempt_id, prior_version, fenced_version, owner_kind, reason, state)
         VALUES (?, ?, ?, ?, ?, ?, 'leader', ?, 'active')",
    )
    .bind(build)
    .bind(&slice.declaration.id)
    .bind(&slice.declaration.project_id)
    .bind(&attempt_id)
    .bind(to_i64(prior_version)?)
    .bind(to_i64(fenced_version)?)
    .bind(reason)
    .execute(&mut *tx)
    .await?;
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
#[allow(dead_code, reason = "Retained for future callers")]
pub(crate) async fn complete_takeover_sqlx(
    tx: &mut SqliteConnection,
    mission: &str,
    build: &str,
    slice_id: &str,
    result_commit: &str,
    summary: &str,
    checks: Option<&[Value]>,
    expected_fenced_version: u64,
) -> sqlx::Result<Value> {
    if !takeovers_installed_sqlx(tx).await?
        || summary.trim().is_empty()
        || summary.len() > 4096
        || !crate::builds::git::oid(result_commit)
    {
        return Ok(json!({"error":"invalid"}));
    }
    let checks_json = match checks {
        Some(list) => {
            let raw = serde_json::to_string(list).map_err(|_| store::invalid_query())?;
            if raw.len() > 16 * 1024 {
                return Ok(json!({"error":"invalid"}));
            }
            Some(raw)
        }
        None => None,
    };
    let active_build: bool = sqlx::query_scalar(ACTIVE_BUILD_QUERY)
        .bind(mission)
        .bind(build)
        .fetch_one(&mut *tx)
        .await?;
    if !active_build {
        return Ok(json!({"error":"stale"}));
    }
    let Lookup::Found(snapshot) = store::lookup_sqlx(tx, mission).await? else {
        return Ok(json!({"error":"stale"}));
    };
    if !installed_sqlx(tx).await? || snapshot.build_id != build || snapshot.graph_state != "ready" {
        return Ok(json!({"error":"stale"}));
    }
    if super::adjustment::pending_sqlx(tx, build).await? {
        return Ok(json!({"error":"blocked","reason":"leader_adjustment_pending"}));
    }
    let Some(slice) = snapshot
        .slices
        .iter()
        .find(|s| s.declaration.id == slice_id && !s.retired)
    else {
        return Ok(json!({"error":"stale"}));
    };
    let merged: bool = sqlx::query_scalar(MERGED_PROJECT_QUERY)
        .bind(build)
        .bind(&slice.declaration.project_id)
        .fetch_one(&mut *tx)
        .await?;
    let observed = observe_sqlx(tx, build, slice).await?;
    if merged || observed.integrated || observed.integration || observed.unsettled() {
        return Ok(json!({"error":"blocked","reason":"result_integrated_or_unsettled"}));
    }
    let Some(target) = active_takeover_sqlx(tx, build, slice_id).await? else {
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
        .ok_or_else(store::invalid_query)?;
    sqlx::query("INSERT INTO lifecycle_completed_attempts(attempt_id, result_commit) VALUES(?, ?)")
        .bind(&target.attempt_id)
        .bind(result_commit)
        .execute(&mut *tx)
        .await?;
    if sqlx::query(
        "UPDATE lifecycle_worker_attempts
            SET state='completed', error_code=NULL, version=?
          WHERE attempt_id=? AND build_id=? AND slice_id=? AND project_id=? AND version=?",
    )
    .bind(to_i64(next_version)?)
    .bind(&target.attempt_id)
    .bind(build)
    .bind(slice_id)
    .bind(&target.project_id)
    .bind(to_i64(expected_fenced_version)?)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        != 1
    {
        return Err(store::invalid_query());
    }
    if sqlx::query(
        "UPDATE work_slice_takeovers
            SET state='completed', summary=?, checks_json=?, result_commit=?
          WHERE build_id=? AND slice_id=? AND attempt_id=? AND state='active'",
    )
    .bind(summary)
    .bind(checks_json)
    .bind(result_commit)
    .bind(build)
    .bind(slice_id)
    .bind(&target.attempt_id)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        != 1
    {
        return Err(store::invalid_query());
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

async fn retry_sqlx(
    tx: &mut SqliteConnection,
    build: &str,
    slice: &Published,
    o: Observed,
) -> sqlx::Result<Value> {
    if has_active_takeover_sqlx(tx, build, &slice.declaration.id).await? {
        return Ok(json!({"error":"blocked","reason":"leader_takeover_active"}));
    }
    if !retry_allowed(&o) {
        return Ok(json!({"error":"blocked","reason":"attempt_not_retryable"}));
    }
    let mut unmet = Vec::new();
    for dep in &slice.declaration.depends_on {
        if !sqlx::query_scalar::<_, bool>(DEPENDENCY_INTEGRATED_QUERY)
            .bind(build)
            .bind(dep)
            .fetch_one(&mut *tx)
            .await?
        {
            unmet.push(dep);
        }
    }
    if !unmet.is_empty() {
        return Ok(json!({"error":"blocked","reason":"unmet_prerequisites","slice_ids":unmet}));
    }
    let id = o.attempt.ok_or_else(store::invalid_query)?;
    if sqlx::query("UPDATE worker_control SET intent='retry' WHERE attempt_id=? AND intent IS NULL")
        .bind(&id)
        .execute(&mut *tx)
        .await?
        .rows_affected()
        != 1
    {
        return Err(store::invalid_query());
    }
    Ok(json!({"queued":true,"slice_id":slice.declaration.id,"attempt_id":id}))
}

async fn cancel_sqlx(
    tx: &mut SqliteConnection,
    build: &str,
    round: u32,
    snapshot: &Snapshot,
    id: &str,
) -> sqlx::Result<Value> {
    let affected = descendants(snapshot, id);
    let mut changes = Vec::new();
    let mut pending = Vec::new();
    // Validate the entire branch before touching any intent or graph row.
    for s in snapshot
        .slices
        .iter()
        .filter(|s| affected.contains(&s.declaration.id))
    {
        let o = observe_sqlx(tx, build, s).await?;
        if cancel_slice_blocked(s, &o) {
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
                sqlx::query("UPDATE worker_control SET intent='cancel' WHERE attempt_id=?")
                    .bind(attempt)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query(
                    "UPDATE lifecycle_worker_attempts SET state='pausing' WHERE attempt_id=?",
                )
                .bind(attempt)
                .execute(&mut *tx)
                .await?;
            } else {
                sqlx::query("UPDATE worker_control SET intent=NULL WHERE attempt_id=?")
                    .bind(attempt)
                    .execute(&mut *tx)
                    .await?;
                // Retain terminal history and change only an actually open attempt.
                sqlx::query(
                    "UPDATE lifecycle_worker_attempts SET state='cancelled',
                       version=version+1,error_code='user_cancelled' WHERE attempt_id=?
                       AND state IN ('prepared','paused','interrupted','waiting_permission')",
                )
                .bind(attempt)
                .execute(&mut *tx)
                .await?;
            }
        }
        if takeovers_installed_sqlx(tx).await? {
            sqlx::query(
                "UPDATE work_slice_takeovers SET state='cancelled' WHERE build_id=? AND slice_id=? AND state='active'",
            )
            .bind(build)
            .bind(&s.declaration.id)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(
            "INSERT INTO toolkit_slice_changes(build_id,slice_id,action,round)
             VALUES(?,?,'cancel',?)",
        )
        .bind(build)
        .bind(&s.declaration.id)
        .bind(round)
        .execute(&mut *tx)
        .await?;
    }
    Ok(json!({"affected_slice_ids":affected,"awaiting_worker_stop":pending}))
}

async fn split_sqlx(
    tx: &mut SqliteConnection,
    build: &str,
    round: u32,
    snapshot: &Snapshot,
    slice: &Published,
    o: Observed,
    proposed: Vec<Declaration>,
) -> sqlx::Result<Value> {
    if has_active_takeover_sqlx(tx, build, &slice.declaration.id).await? {
        return Ok(json!({"error":"blocked","reason":"leader_takeover_active"}));
    }
    if split_slice_blocked(slice, &o) {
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
    let raw = serde_json::to_string(&proposed).map_err(|_| store::invalid_query())?;
    if raw.len() > 32 * 1024
        || split_graph(&mut graph, &mut retired, id, proposed.clone()).is_none()
    {
        return Ok(json!({"error":"invalid","reason":"invalid_replacement_graph"}));
    }
    sqlx::query(
        "INSERT INTO toolkit_slice_changes(build_id,slice_id,action,round,replacements)
         VALUES(?,?,'split',?,?)",
    )
    .bind(build)
    .bind(id)
    .bind(round)
    .bind(raw)
    .execute(&mut *tx)
    .await?;
    Ok(json!({"replaced_slice_id":id,"replacement_slice_ids":
        proposed.iter().map(|s| &s.id).collect::<Vec<_>>() }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use reylo::sqlx::{Connection as _, sqlite::SqliteConnectOptions};
    use uuid::Uuid;

    struct Fixture {
        db: SqliteConnection,
        mission: String,
        build: String,
        project: String,
    }

    impl Fixture {
        async fn new() -> Self {
            let options = SqliteConnectOptions::new()
                .in_memory(true)
                .foreign_keys(true);
            let mut db = SqliteConnection::connect_with(&options).await.unwrap();
            sqlx::raw_sql(concat!(
                "CREATE TABLE mission_approvals(sequence INTEGER PRIMARY KEY, mission_id TEXT UNIQUE);",
                include_str!("../../../tests/fixtures/schema/delivery-gate.sql"),
                include_str!("../../../tests/fixtures/schema/build.sql"),
                include_str!("../../../tests/fixtures/schema/work-slices.sql"),
                include_str!("../../../tests/fixtures/schema/lifecycle.sql"),
                include_str!("../../../tests/fixtures/schema/workers.sql"),
                include_str!("../../../tests/fixtures/schema/integration.sql"),
                "CREATE TABLE toolkit_slice_changes (
                      build_id TEXT NOT NULL, slice_id TEXT NOT NULL,
                      action TEXT NOT NULL, round INTEGER NOT NULL, replacements TEXT,
                      PRIMARY KEY(build_id,slice_id));",
                include_str!("../../../tests/fixtures/schema/work-slice-takeovers.sql"),
            ))
            .execute(&mut db)
            .await
            .unwrap();
            let mission = Uuid::new_v4().to_string();
            let build = Uuid::new_v4().to_string();
            let project = Uuid::new_v4().to_string();
            sqlx::query("INSERT INTO mission_approvals(mission_id) VALUES(?)")
                .bind(&mission)
                .execute(&mut db)
                .await
                .unwrap();
            sqlx::query("INSERT INTO mission_delivery_gate VALUES(?,1,1,?)")
                .bind(&mission)
                .bind(&build)
                .execute(&mut db)
                .await
                .unwrap();
            sqlx::query("INSERT INTO build_authorizations(build_id,mission_id,revision,specification,state,error) VALUES(?,?,1,'{}','ready',NULL)")
                .bind(&build)
                .bind(&mission)
                .execute(&mut db)
                .await
                .unwrap();
            sqlx::query(
                "INSERT INTO build_members VALUES(?,?,'refs/heads/main',?,'m','{}',
                'directory','/unused','ready',NULL)",
            )
            .bind(&build)
            .bind(&project)
            .bind("a".repeat(40))
            .execute(&mut db)
            .await
            .unwrap();
            let graph = json!({"slices":[
                Self::decl(&project,"a",&[]),
                Self::decl(&project,"b",&["a"]),
                Self::decl(&project,"c",&["b"]),
                Self::decl(&project,"d",&[]),
            ]});
            sqlx::query("INSERT INTO slice_generations VALUES(?,'generation','ready',NULL,?)")
                .bind(&build)
                .bind(graph.to_string())
                .execute(&mut db)
                .await
                .unwrap();
            sqlx::query(
                "INSERT INTO lifecycle_state(build_id,phase,round,version)
                VALUES(?,'build',1,1)",
            )
            .bind(&build)
            .execute(&mut db)
            .await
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

        async fn reserve(&mut self, slice: &str, state: &str) -> String {
            let attempt = Uuid::new_v4().to_string();
            let branch = format!("sakti/w/{}/{}", self.mission, attempt);
            let path = format!("/unused/{attempt}");
            let tip = "a".repeat(40);
            sqlx::query(
                "INSERT INTO slice_attempts VALUES(?,?,?,?,?,?,?,'directory','prepared',NULL)",
            )
            .bind(&self.build)
            .bind(slice)
            .bind(&self.project)
            .bind(&attempt)
            .bind(&tip)
            .bind(&branch)
            .bind(&path)
            .execute(&mut self.db)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO lifecycle_worker_attempts VALUES(?,?,?,?,?,?,?,'directory',?,
                   1,'full_access',NULL)",
            )
            .bind(&attempt)
            .bind(&self.build)
            .bind(slice)
            .bind(&self.project)
            .bind(&tip)
            .bind(&branch)
            .bind(&path)
            .bind(state)
            .execute(&mut self.db)
            .await
            .unwrap();
            sqlx::query("INSERT INTO lifecycle_current_workers VALUES(?,?,?,?)")
                .bind(&self.build)
                .bind(slice)
                .bind(&self.project)
                .bind(&attempt)
                .execute(&mut self.db)
                .await
                .unwrap();
            sqlx::query("INSERT INTO worker_control(attempt_id,selection_json) VALUES(?,'{}')")
                .bind(&attempt)
                .execute(&mut self.db)
                .await
                .unwrap();
            attempt
        }

        async fn call(&mut self, args: Value) -> Value {
            let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await.unwrap();
            let result = manage_sqlx(&mut tx, &self.mission, &self.build, &args)
                .await
                .unwrap();
            tx.commit().await.unwrap();
            result
        }

        async fn snapshot(&mut self) -> Snapshot {
            let Lookup::Found(snapshot) = store::lookup_sqlx(&mut self.db, &self.mission)
                .await
                .unwrap()
            else {
                panic!("missing graph")
            };
            snapshot
        }
    }

    #[tokio::test]
    async fn leader_slice_retry_checks_dependencies_and_preserves_attempt() {
        let mut f = Fixture::new().await;
        let attempt = f.reserve("b", "failed").await;
        let result = f.call(json!({"slice_id":"b","action":"retry"})).await;
        assert_eq!(result["reason"], "unmet_prerequisites");
        assert_eq!(result["slice_ids"], json!(["a"]));
        let intent: Option<String> =
            sqlx::query_scalar("SELECT intent FROM worker_control WHERE attempt_id=?")
                .bind(&attempt)
                .fetch_one(&mut f.db)
                .await
                .unwrap();
        assert!(intent.is_none());
    }

    #[tokio::test]
    async fn leader_slice_cancel_waits_for_reap_and_blocks_concurrent_integration() {
        let mut f = Fixture::new().await;
        let a = f.reserve("a", "running").await;
        let c = f.reserve("c", "completed").await;
        sqlx::query(
            "INSERT INTO worker_runs(operation_id,attempt_id,generation,dispatch)
             VALUES('run',?,1,'dispatched')",
        )
        .bind(&a)
        .execute(&mut f.db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO lifecycle_completed_attempts VALUES(?,?)")
            .bind(&c)
            .bind("b".repeat(40))
            .execute(&mut f.db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO wi_operations(operation_id,build_id,slice_id,project_id,attempt_id,evidence,state)
             VALUES('integrate',?,'c',?,?,'{}','checking')")
            .bind(&f.build)
            .bind(&f.project)
            .bind(&c)
            .execute(&mut f.db)
            .await
            .unwrap();
        let request = json!({"slice_id":"a","action":"cancel"});
        assert_eq!(f.call(request.clone()).await["reason"], "unsettled_slice");
        assert!(
            retired_ids_sqlx(&mut f.db, &f.build)
                .await
                .unwrap()
                .is_empty()
        );
        // A different DB snapshot in which this completion never happened.
        sqlx::query("DELETE FROM wi_operations WHERE operation_id='integrate'")
            .execute(&mut f.db)
            .await
            .unwrap();
        sqlx::query("DELETE FROM lifecycle_completed_attempts WHERE attempt_id=?")
            .bind(&c)
            .execute(&mut f.db)
            .await
            .unwrap();
        sqlx::query("UPDATE lifecycle_worker_attempts SET state='failed' WHERE attempt_id=?")
            .bind(&c)
            .execute(&mut f.db)
            .await
            .unwrap();
        let result = f.call(request).await;
        assert_eq!(result["affected_slice_ids"], json!(["a", "b", "c"]));
        assert_eq!(result["awaiting_worker_stop"], json!(["a"]));
        let snapshot = f.snapshot().await;
        let a_item = snapshot
            .slices
            .iter()
            .find(|s| s.declaration.id == "a")
            .unwrap();
        assert_eq!(
            retired_settled_sqlx(&mut f.db, &f.build, a_item)
                .await
                .unwrap(),
            None
        );
        assert!(
            !snapshot
                .slices
                .iter()
                .find(|s| s.declaration.id == "d")
                .unwrap()
                .retired
        );
        sqlx::query("UPDATE worker_runs SET reaped=1 WHERE operation_id='run'")
            .execute(&mut f.db)
            .await
            .unwrap();
        sqlx::query("UPDATE worker_control SET intent=NULL WHERE attempt_id=?")
            .bind(&a)
            .execute(&mut f.db)
            .await
            .unwrap();
        sqlx::query("UPDATE lifecycle_worker_attempts SET state='cancelled' WHERE attempt_id=?")
            .bind(&a)
            .execute(&mut f.db)
            .await
            .unwrap();
        assert_eq!(
            retired_settled_sqlx(&mut f.db, &f.build, a_item)
                .await
                .unwrap(),
            Some(true)
        );
    }

    #[tokio::test]
    async fn leader_slice_split_rewires_both_edges_preserves_history_and_replays_next_round() {
        let mut f = Fixture::new().await;
        let a = f.reserve("a", "completed").await;
        sqlx::query("INSERT INTO lifecycle_completed_attempts VALUES(?,?)")
            .bind(&a)
            .bind("b".repeat(40))
            .execute(&mut f.db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO lifecycle_integrations VALUES(?,'a',?,?,?,?)")
            .bind(&f.build)
            .bind(&f.project)
            .bind(&a)
            .bind("a".repeat(40))
            .bind("b".repeat(40))
            .execute(&mut f.db)
            .await
            .unwrap();
        let b = f.reserve("b", "failed").await;
        let cyclic = json!({"slice_id":"b","action":"split","subtasks":[
            Fixture::decl(&f.project,"x",&["y"]),
            Fixture::decl(&f.project,"y",&["x"]),
        ]});
        assert_eq!(f.call(cyclic).await["reason"], "invalid_replacement_graph");
        assert!(
            retired_ids_sqlx(&mut f.db, &f.build)
                .await
                .unwrap()
                .is_empty()
        );
        let split = json!({"slice_id":"b","action":"split","subtasks":[
            Fixture::decl(&f.project,"x",&[]),
            Fixture::decl(&f.project,"y",&["x"]),
        ]});
        let result = f.call(split).await;
        assert_eq!(result["replacement_slice_ids"], json!(["x", "y"]));
        let repair = json!([Fixture::decl(&f.project, "later", &["x", "c"])]);
        sqlx::query("UPDATE lifecycle_state SET round=2 WHERE build_id=?")
            .bind(&f.build)
            .execute(&mut f.db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO lifecycle_rework VALUES(?,2,?)")
            .bind(&f.build)
            .bind(repair.to_string())
            .execute(&mut f.db)
            .await
            .unwrap();
        let snap = f.snapshot().await;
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

    #[tokio::test]
    async fn leader_takeover_fences_worker_blocks_retry_and_completes_for_integration() {
        let mut f = Fixture::new().await;
        let a = f.reserve("a", "running").await;
        // Cannot steal an actively running Worker.
        let denied = f
            .call(json!({
                "slice_id": "a",
                "action": "take_over",
                "reason": "Want to take over while running"
            }))
            .await;
        assert_eq!(denied["error"], "blocked");
        assert_eq!(denied["reason"], "worker_not_stopped_for_takeover");

        // Once the Worker fails and stops cleanly, Leader may take over.
        sqlx::query(
            "UPDATE lifecycle_worker_attempts SET state='failed', error_code='protocol_error' WHERE attempt_id=?",
        )
        .bind(&a)
        .execute(&mut f.db)
        .await
        .unwrap();
        let taken = f
            .call(json!({
                "slice_id": "a",
                "action": "take_over",
                "reason": "Worker failed after partial progress; finishing small remainder"
            }))
            .await;
        assert_eq!(taken["taken_over"], true);
        assert_eq!(taken["slice_id"], "a");
        assert_eq!(taken["project"], "slice:a");
        assert_eq!(taken["attempt_id"], a);
        assert_eq!(taken["owner_kind"], "leader");
        assert_eq!(taken["prior_version"], 1);
        assert_eq!(taken["fenced_version"], 2);

        // Prior Worker attempt is now fenced at version 2 with state='cancelled'.
        let (state, version, err): (String, i64, Option<String>) = sqlx::query_as(
            "SELECT state, version, error_code FROM lifecycle_worker_attempts WHERE attempt_id=?",
        )
        .bind(&a)
        .fetch_one(&mut f.db)
        .await
        .unwrap();
        assert_eq!(state, "cancelled");
        assert_eq!(version, 2);
        assert_eq!(err.as_deref(), Some("leader_takeover"));

        // Retry and split are blocked while takeover is active.
        assert_eq!(
            f.call(json!({"slice_id":"a","action":"retry"})).await["reason"],
            "leader_takeover_active"
        );
        assert_eq!(
            f.call(json!({
                "slice_id":"a",
                "action":"split",
                "subtasks":[Fixture::decl(&f.project,"a1",&[])]
            }))
            .await["reason"],
            "leader_takeover_active"
        );

        // orchestration.status surfaces owner_kind='leader' and active takeover details.
        let mut tx = f.db.begin_with("BEGIN IMMEDIATE").await.unwrap();
        let st = status_sqlx(&mut tx, &f.mission, &f.build).await.unwrap();
        let slice_a = st["slices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == "a")
            .unwrap();
        assert_eq!(slice_a["owner_kind"], "leader");
        assert_eq!(slice_a["takeover"]["state"], "active");
        assert_eq!(slice_a["takeover"]["project"], "slice:a");
        tx.commit().await.unwrap();

        // Stale fenced version cannot complete takeover.
        let commit = "c".repeat(40);
        {
            let mut tx = f.db.begin_with("BEGIN IMMEDIATE").await.unwrap();
            let stale = complete_takeover_sqlx(
                &mut tx,
                &f.mission,
                &f.build,
                "a",
                &commit,
                "Finished slice",
                None,
                1,
            )
            .await
            .unwrap();
            assert_eq!(stale["error"], "stale");
            tx.rollback().await.unwrap();
        }

        // Exact fenced version completes takeover and feeds lifecycle_completed_attempts.
        {
            let mut tx = f.db.begin_with("BEGIN IMMEDIATE").await.unwrap();
            let done = complete_takeover_sqlx(
                &mut tx,
                &f.mission,
                &f.build,
                "a",
                &commit,
                "Finished remaining edit and ran tests",
                Some(&[json!({"command":"cargo test","exit_code":0})]),
                2,
            )
            .await
            .unwrap();
            assert_eq!(done["completed"], true);
            assert_eq!(done["result_commit"], commit);
            assert_eq!(done["integration_queued"], true);
            tx.commit().await.unwrap();
        }
        let (final_state, final_version, recorded_commit): (String, i64, String) = sqlx::query_as(
            "SELECT a.state, a.version, c.result_commit
               FROM lifecycle_worker_attempts a
               JOIN lifecycle_completed_attempts c USING(attempt_id)
              WHERE a.attempt_id=?",
        )
        .bind(&a)
        .fetch_one(&mut f.db)
        .await
        .unwrap();
        assert_eq!(final_state, "completed");
        assert_eq!(final_version, 3);
        assert_eq!(recorded_commit, commit);
        assert!(
            active_takeovers_sqlx(&mut f.db, &f.build)
                .await
                .unwrap()
                .is_empty()
        );
    }
}
