use super::graph::{Declaration, Graph};
use crate::{builds::git, db};
#[cfg(test)]
use reylo::sqlx::Connection as _;
use reylo::sqlx::{self, SqliteConnection};
use sakti_protocol::AgentSelection;
use serde::Serialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};
use uuid::Uuid;

#[derive(Clone)]
pub(crate) struct Store(pub Arc<PathBuf>);

impl Store {
    pub async fn connect(&self, policy: db::Policy) -> sqlx::Result<SqliteConnection> {
        db::connect_sqlite(&self.0.join("host.sqlite3"), policy).await
    }

    pub async fn write<T>(
        &self,
        policy: db::Policy,
        action: impl AsyncFnOnce(&mut SqliteConnection) -> sqlx::Result<T>,
    ) -> sqlx::Result<T> {
        db::write_sqlite(&self.0.join("host.sqlite3"), policy, action).await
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

const LEDGER_QUERY: &str =
    "SELECT b.mission_id,b.revision,b.specification FROM build_authorizations b
     JOIN mission_delivery_gate d USING(mission_id,build_id)
     WHERE b.build_id=? AND b.state='ready' AND d.approved_revision=b.revision
       AND d.spec_revision=b.revision
       AND NOT EXISTS (SELECT 1 FROM build_members m WHERE m.build_id=b.build_id AND m.state!='ready')
       AND (SELECT count(*) FROM build_members m WHERE m.build_id=b.build_id) =
           (SELECT count(*) FROM mission_members m WHERE m.mission_id=b.mission_id)";
const LEDGER_MEMBERS_QUERY: &str =
    "SELECT m.project_id,m.base_branch,m.base_commit,m.branch,m.location,m.path,m.directory_id,
            a.project_id IS NOT NULL
     FROM build_members m LEFT JOIN mission_members a ON a.mission_id=? AND a.project_id=m.project_id
     WHERE m.build_id=? ORDER BY m.project_id";

fn validate_ledger(mission: &str, build: &str, members: &[Member]) -> bool {
    uuid(mission).as_deref() == Some(mission)
        && uuid(build).as_deref() == Some(build)
        && (1..=8).contains(&members.len())
        && members.iter().all(|m| {
            uuid(&m.id).as_ref() == Some(&m.id)
                && m.branch == format!("sakti/m/{mission}/{}", m.id)
                && git::branch(&m.base_branch)
                && git::oid(&m.base_commit)
        })
}

pub(crate) async fn ledger_sqlx(
    db: &mut SqliteConnection,
    build: &str,
) -> sqlx::Result<Option<Ledger>> {
    let row: Option<(String, u32, String)> = sqlx::query_as(LEDGER_QUERY)
        .bind(build)
        .fetch_optional(&mut *db)
        .await?;
    let Some((mission, revision, specification)) = row else {
        return Ok(None);
    };
    type MemberRow = (String, String, String, String, String, String, String, bool);
    let rows: Vec<MemberRow> = sqlx::query_as(LEDGER_MEMBERS_QUERY)
        .bind(&mission)
        .bind(build)
        .fetch_all(&mut *db)
        .await?;
    let mut members = Vec::with_capacity(rows.len());
    for (id, base_branch, base_commit, branch, location, path, directory_id, present) in rows {
        if !present {
            return Err(invalid_query());
        }
        members.push(Member {
            id,
            base_branch,
            base_commit,
            branch,
            location,
            path,
            directory_id,
        });
    }
    if !validate_ledger(&mission, build, &members) {
        return Err(invalid_query());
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
pub(crate) async fn begin_sqlx(db: &mut SqliteConnection) -> sqlx::Result<Option<Intent>> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let candidates: Vec<String> = sqlx::query_scalar(
        "SELECT b.build_id FROM build_authorizations b JOIN mission_approvals a USING(mission_id)
         LEFT JOIN slice_generations g USING(build_id)
         WHERE b.state='ready' AND g.build_id IS NULL ORDER BY a.sequence",
    )
    .fetch_all(&mut *tx)
    .await?;
    let mut next = None;
    for id in candidates {
        if enabled_sqlx(&mut tx, &id).await? {
            next = Some(id);
            break;
        }
    }
    let Some(build) = next else {
        tx.rollback().await?;
        return Ok(None);
    };
    let ledger = ledger_sqlx(&mut tx, &build)
        .await?
        .ok_or_else(invalid_query)?;
    let operation = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO slice_generations(build_id,operation_id,state) VALUES(?,?,'planning')",
    )
    .bind(&build)
    .bind(&operation)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some(Intent { ledger, operation }))
}

#[cfg(test)]
pub(crate) type Submission = std::result::Result<String, &'static str>;

#[cfg(test)]
pub(crate) async fn finish_sqlx(
    db: &mut SqliteConnection,
    intent: &Intent,
    result: &Submission,
) -> sqlx::Result<()> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let (state, error, graph) = match result {
        Ok(json)
            if ledger_sqlx(&mut tx, &intent.ledger.build).await?.as_ref()
                == Some(&intent.ledger) =>
        {
            ("ready", None, Some(json.as_str()))
        }
        Ok(_) => ("failed", Some("project_unavailable"), None),
        Err("host_interrupted") => ("interrupted", Some("host_interrupted"), None),
        Err(code) => ("failed", Some(*code), None),
    };
    if sqlx::query(
        "UPDATE slice_generations SET state=?,error_code=?,graph=?
         WHERE build_id=? AND operation_id=? AND state='planning'",
    )
    .bind(state)
    .bind(error)
    .bind(graph)
    .bind(&intent.ledger.build)
    .bind(&intent.operation)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        != 1
    {
        return Err(invalid_query());
    }
    tx.commit().await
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) todos: Option<Vec<crate::worker_execution::todos::Item>>,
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

const GRAPH_STATE: &str = "SELECT b.build_id,coalesce(g.state,'pending'),g.error_code,g.graph
     FROM mission_approvals a LEFT JOIN build_authorizations b USING(mission_id)
     LEFT JOIN slice_generations g USING(build_id) WHERE a.mission_id=?";
const ATTEMPTS: &str =
    "SELECT slice_id,project_id,state,attempt_id,base_commit,branch,error_code,path,directory_id
     FROM slice_attempts WHERE build_id=?";
const ROUND: &str = "SELECT round FROM lifecycle_state WHERE build_id=?";
const REWORK: &str =
    "SELECT round,graph_json FROM lifecycle_rework WHERE build_id=? ORDER BY round";
const LIFECYCLE_INSTALLED: &str =
    "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='lifecycle_state')";
const BUILD_MEMBERS: &str = "SELECT project_id FROM build_members WHERE build_id=?";

type Gate = (Option<String>, String, Option<String>, Option<String>);
type AttemptRow = (
    String,
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    String,
    Option<String>,
);

pub(crate) async fn lookup_sqlx(db: &mut SqliteConnection, mid: &str) -> sqlx::Result<Lookup> {
    let gate: Option<Gate> = sqlx::query_as(GRAPH_STATE)
        .bind(mid)
        .fetch_optional(&mut *db)
        .await?;
    let Some((build, state, error, graph)) = gate else {
        return Ok(Lookup::MissingMission);
    };
    let Some(build) = build else {
        return Ok(Lookup::MissingBuild);
    };
    let rows: Vec<AttemptRow> = sqlx::query_as(ATTEMPTS)
        .bind(&build)
        .fetch_all(&mut *db)
        .await?;
    let (graph, retired) = match graph {
        Some(raw) => {
            let mut graph = super::graph::parse(&raw, |_| true).ok_or_else(invalid_graph)?;
            let mut retired = std::collections::BTreeSet::new();
            if sqlx::query_scalar::<_, bool>(LIFECYCLE_INSTALLED)
                .fetch_one(&mut *db)
                .await?
            {
                let last: u32 = sqlx::query_scalar(ROUND)
                    .bind(&build)
                    .fetch_optional(&mut *db)
                    .await?
                    .unwrap_or(1);
                let patches: Vec<(u32, String)> = sqlx::query_as(REWORK)
                    .bind(&build)
                    .fetch_all(&mut *db)
                    .await?;
                let mut round = 1u32;
                super::toolkit::apply_round_sqlx(db, &build, round, &mut graph, &mut retired)
                    .await?;
                for (recorded_round, raw) in patches {
                    round = append_rework(
                        &build,
                        &mut graph,
                        &retired,
                        round,
                        recorded_round,
                        last,
                        &raw,
                    )
                    .ok_or_else(invalid_graph)?;
                    super::toolkit::apply_round_sqlx(db, &build, round, &mut graph, &mut retired)
                        .await?;
                }
                let members = sqlx::query_scalar::<_, String>(BUILD_MEMBERS)
                    .bind(&build)
                    .fetch_all(&mut *db)
                    .await?
                    .into_iter()
                    .collect();
                if !valid_extension(&graph, &members, round, last) {
                    return Err(invalid_graph());
                }
            }
            (Some(graph), retired)
        }
        None => (None, Default::default()),
    };
    assemble(mid, build, state, error, graph, &retired, rows).ok_or_else(invalid_graph)
}

fn invalid_graph() -> sqlx::Error {
    sqlx::Error::Protocol("Invalid persisted Work Slice graph".into())
}

pub(super) fn invalid_query() -> sqlx::Error {
    sqlx::Error::Protocol("Invalid Work Slice query".into())
}

fn assemble(
    mission: &str,
    build: String,
    state: String,
    error: Option<String>,
    graph: Option<Graph>,
    retired: &std::collections::BTreeSet<String>,
    rows: Vec<AttemptRow>,
) -> Option<Lookup> {
    let mut attempts = BTreeMap::new();
    for (slice, project, state, attempt_id, base_commit, branch, error_code, path, directory_id) in
        rows
    {
        if uuid(&attempt_id).as_ref() != Some(&attempt_id)
            || (branch != format!("sakti/w/{mission}/{attempt_id}")
                && !(slice == "builder" && branch == format!("sakti/m/{mission}/{project}")))
            || !git::oid(&base_commit)
        {
            return None;
        }
        attempts.insert(
            slice,
            (
                project,
                state,
                Attempt {
                    attempt_id,
                    base_commit,
                    branch,
                    error_code,
                    path,
                    directory_id,
                },
            ),
        );
    }
    let mut slices = Vec::new();
    for declaration in graph.into_iter().flat_map(|graph| graph.slices) {
        let (state, attempt) = match attempts.remove(&declaration.id) {
            Some((pid, state, a)) if pid == declaration.project_id => (state, Some(a)),
            Some(_) => return None,
            None => ("pending".into(), None),
        };
        slices.push(Published {
            retired: retired.contains(&declaration.id),
            declaration,
            worker: None,
            state,
            attempt,
            todos: None,
        });
    }
    (attempts.is_empty() && uuid(&build).as_ref() == Some(&build)).then_some(Lookup::Found(
        Snapshot {
            build_id: build,
            graph_state: state,
            error_code: error,
            slices,
        },
    ))
}

pub(crate) async fn approved_selection_sqlx(
    db: &mut SqliteConnection,
    mid: &str,
) -> sqlx::Result<(String, AgentSelection)> {
    let raw: String =
        sqlx::query_scalar("SELECT selection_json FROM mission_approvals WHERE mission_id=?")
            .bind(mid)
            .fetch_one(&mut *db)
            .await?;
    let approved = serde_json::from_str(&raw).map_err(|_| invalid_query())?;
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
pub(super) async fn project(
    db: &mut SqliteConnection,
    mid: &str,
    graph: &mut Snapshot,
) -> sqlx::Result<()> {
    if graph.slices.is_empty() {
        return Ok(());
    }
    let raw: String =
        sqlx::query_scalar("SELECT selection_json FROM mission_approvals WHERE mission_id=?")
            .bind(mid)
            .fetch_one(&mut *db)
            .await?;
    let approved = serde_json::from_str(&raw).map_err(|_| invalid_graph())?;
    let installed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='worker_control')",
    )
    .fetch_one(&mut *db)
    .await?;
    let mut todos = crate::worker_execution::todos::project(db, &graph.build_id).await?;
    for item in &mut graph.slices {
        let d = &item.declaration;
        item.todos = todos.remove(&d.id);
        let bound: Option<(String, Option<String>)> = match &item.attempt {
            Some(a) if installed => {
                sqlx::query_as(
                    "SELECT k.selection_json,w.error_code FROM lifecycle_current_workers x
                 JOIN lifecycle_worker_attempts w USING(attempt_id,build_id,slice_id,project_id)
                 LEFT JOIN worker_control k USING(attempt_id)
                 WHERE x.build_id=? AND x.slice_id=? AND x.project_id=? AND x.attempt_id=?",
                )
                .bind(&graph.build_id)
                .bind(&d.id)
                .bind(&d.project_id)
                .bind(&a.attempt_id)
                .fetch_optional(&mut *db)
                .await?
            }
            _ => None,
        };
        let frozen = bound.is_some();
        let (choice, blocker) = match bound {
            Some((raw, code)) => (
                serde_json::from_str(&raw).map_err(|_| invalid_graph())?,
                code,
            ),
            None => (
                crate::lifecycle_contract::resolve_worker(d.worker.as_ref(), &approved),
                None,
            ),
        };
        item.worker = Some(WorkerView {
            worker_selection: selection_view(&choice, d.worker.is_some(), frozen),
            worker_blocker: blocker.filter(|code| {
                item.attempt.as_ref().and_then(|a| a.error_code.as_ref()) != Some(code)
            }),
        });
    }
    Ok(())
}

pub(crate) async fn installed_sqlx(db: &mut SqliteConnection) -> sqlx::Result<bool> {
    sqlx::query_scalar::<_, bool>(LIFECYCLE_INSTALLED)
        .fetch_one(&mut *db)
        .await
}

const ENABLED_QUERY: &str = "SELECT NOT EXISTS(SELECT 1 FROM lifecycle_state WHERE build_id=?
     AND (phase!='build' OR resume_required=1 OR blocker='leader_approval_required'))";

pub(crate) async fn enabled_sqlx(db: &mut SqliteConnection, build: &str) -> sqlx::Result<bool> {
    if !installed_sqlx(db).await? {
        return Ok(true);
    }
    sqlx::query_scalar::<_, bool>(ENABLED_QUERY)
        .bind(build)
        .fetch_one(&mut *db)
        .await
}

fn append_rework(
    build: &str,
    graph: &mut Graph,
    retired: &std::collections::BTreeSet<String>,
    previous: u32,
    recorded: u32,
    last: u32,
    raw: &str,
) -> Option<u32> {
    use sakti_scheduler::{Mission, SliceState, schedule};
    let round = previous.checked_add(1)?;
    if recorded != round || round > last || raw.len() > 32 * 1024 {
        return None;
    }
    let supplemental: Vec<Declaration> = serde_json::from_str(raw).ok()?;
    if !(1..=64).contains(&supplemental.len())
        || serde_json::to_value(&supplemental).ok() != serde_json::from_str::<Value>(raw).ok()
    {
        return None;
    }
    graph.slices.extend(supplemental);
    // Validate each prefix so a slice cannot depend on a future round.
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
        return None;
    }
    schedule(&[mission], 0, None).ok()?;
    Some(round)
}

fn valid_extension(
    graph: &Graph,
    members: &std::collections::BTreeSet<String>,
    round: u32,
    last: u32,
) -> bool {
    round == last
        && graph.slices.iter().all(|s| {
            (1..=64).contains(&s.id.len())
                && s.id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                && s.depends_on.len() <= 32
                && s.worker
                    .as_ref()
                    .is_none_or(crate::lifecycle_contract::valid_worker)
                && !s.title.trim().is_empty()
                && s.title.len() <= 128
                && !s.objective.trim().is_empty()
                && s.objective.len() <= 2048
                && members.contains(&s.project_id)
        })
}

impl Published {
    pub(crate) fn slice(&self) -> crate::lifecycle_contract::SliceDeclaration {
        self.declaration.clone()
    }
}
