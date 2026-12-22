//! Conversational Project setup with a reviewed worktree and local integration.
mod codemode;
#[cfg(test)]
pub(crate) mod fixture;
mod git;
pub(crate) mod recovery;
mod session;

use axum::{
    Json, Router,
    extract::{Path as RoutePath, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use sakti_protocol::AgentSelection;
use sakti_runtime_contract::prompts;
use sakti_runtime_contract::{ContextExchange, RunEvent, RunPurpose, RunRequest};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::sync::{Mutex, mpsc, watch};
use uuid::Uuid;

use crate::{
    agents::Agents,
    db,
    lifecycle_contract::PermissionMode,
    plan::native::{Checkpoint, NativePlan},
    projects::{git::GitCheckout, workflow_skills},
};

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
enum Error {
    Unknown,
    Invalid,
    Conflict,
    CompletionConflict(String),
    Unsettled,
    Git,
    Runtime,
    Store,
}

impl From<rusqlite::Error> for Error {
    fn from(_: rusqlite::Error) -> Self {
        Self::Store
    }
}
impl From<serde_json::Error> for Error {
    fn from(_: serde_json::Error) -> Self {
        Self::Store
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            Self::CompletionConflict(message) => {
                return (StatusCode::CONFLICT, Json(json!({ "message": message }))).into_response();
            }
            Self::Unknown => (StatusCode::NOT_FOUND, "Project not found."),
            Self::Invalid => (StatusCode::BAD_REQUEST, "Invalid onboarding request."),
            Self::Conflict => (
                StatusCode::CONFLICT,
                "The checkout or review changed. Check the Project before trying again.",
            ),
            Self::Unsettled => (
                StatusCode::CONFLICT,
                "The previous onboarding turn or approval has not settled. Review its outcome before starting another turn.",
            ),
            Self::Git => (
                StatusCode::CONFLICT,
                "Git could not finish setup. Check the checkout, Git identity, and index, then try again.",
            ),
            Self::Runtime => (
                StatusCode::CONFLICT,
                "Set an available default agent in Providers first.",
            ),
            Self::Store => (
                StatusCode::SERVICE_UNAVAILABLE,
                "Could not save Project onboarding.",
            ),
        };
        (status, Json(json!({ "message": message }))).into_response()
    }
}

type Active = (String, watch::Sender<bool>, watch::Receiver<bool>);

#[derive(Clone)]
struct Service {
    root: Arc<PathBuf>,
    role_recovery: Option<recovery::RoleRecovery>,
    agents: Agents,
    harnesses: crate::harnesses::Harnesses,
    stop: watch::Receiver<bool>,
    #[cfg(test)]
    driver: Option<fixture::Driver>,
    active: Arc<Mutex<HashMap<String, Active>>>,
    mutations: Arc<Mutex<HashMap<String, Weak<Mutex<()>>>>>,
}

#[derive(Debug, Deserialize, Serialize)]
struct Exchange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selection: Option<AgentSelection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    completed: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    continuation_ids: Vec<String>,
    user: String,
    assistant: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct PendingDirtyCommit {
    id: String,
    message: String,
    notice: git::Changes,
    #[serde(default)]
    authorized_oid: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct ReadyPayload {
    summary: String,
    captain_handoff: String,
    workflow_skills: Option<[Vec<String>; 4]>,
    workflow: Option<Value>,
    allow_no_changes: bool,
    diff: git::WorktreeDiff,
    scripts: Vec<Value>,
}

#[derive(Deserialize, Serialize)]
struct Session {
    #[serde(default = "default_permission_mode")]
    permission_mode: PermissionMode,
    branch: String,
    attempt: String,
    state: Phase,
    #[serde(default)]
    history: Vec<Exchange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recovery: Option<recovery::Evidence>,
    #[serde(default)]
    restart_interrupted: bool,
    #[serde(default)]
    stop_requested: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pi_checkpoint: Option<Checkpoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    native_checkpoint: Option<Checkpoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    position: Option<crate::plan::native::SessionPosition>,
    #[serde(default)]
    continuity: crate::plan::native::ContinuityState,
    #[serde(default)]
    uncertain_dispatch: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    admission: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dispatch_binding: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    catalog_revision: Option<String>,
    #[serde(default)]
    worktree_path: Option<PathBuf>,
    #[serde(default)]
    worktree_identity: Option<(u64, u64)>,
    #[serde(default, alias = "baseline")]
    base_commit: Option<String>,
    #[serde(default)]
    dirty_checkout: Option<git::Changes>,
    #[serde(default)]
    pending_dirty_commit: Option<PendingDirtyCommit>,
    #[serde(default)]
    confirmed_dirty_commit: Option<(String, String)>,
    #[serde(default)]
    ready_payload: Option<ReadyPayload>,
    #[serde(default)]
    draft_workflow_skills: Option<[Vec<String>; 4]>,
    #[serde(default)]
    integration_oid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    integration_base: Option<String>,
    #[serde(default)]
    notice: Option<String>,
    #[serde(default)]
    workflow: Option<workflow_skills::Workflow>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Running,
    Discussing,
    Ready,
    Failed,
    Done,
    Cancelled,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Prepare {
        permission_mode: Option<PermissionMode>,
    },
    Start {
        permission_mode: Option<PermissionMode>,
        // Older Clients still include both fields. Neither authorizes a commit.
        #[serde(default, rename = "token")]
        _token: Option<String>,
        #[serde(default)]
        commit_existing: bool,
    },
    Message {
        text: String,
        selection: Option<AgentSelection>,
    },
    SetPermissionMode {
        attempt: String,
        permission_mode: PermissionMode,
    },
    Confirm {
        proposal_id: String,
    },
    Reject {
        proposal_id: String,
    },
    Complete {
        attempt: String,
    },
    Cancel {
        attempt: String,
    },
    Stop {
        attempt: String,
    },
}

struct Turn {
    continuation: bool,
    permission_mode: PermissionMode,
    draft_workflow_skills: Option<[Vec<String>; 4]>,
    repo: GitCheckout,
    checkout_ids: codemode::CheckoutIds,
    policy: Arc<crate::harnesses::toolkits::workspace::paths::PathPolicy>,
    base: String,
    branch: String,
    native: session::Prepared,
}
enum Next {
    Idle(&'static str),
    Run(Box<RunRequest>, Box<Turn>),
}

const MAX_REPLY_BYTES: usize = 32 * 1024;

#[allow(
    dead_code,
    reason = "preserve the onboarding-only router for standalone composition"
)]
pub(crate) fn router(
    root: PathBuf,
    agents: Agents,
    harnesses: crate::harnesses::Harnesses,
    stop: watch::Receiver<bool>,
) -> Router {
    build_router(root, agents, harnesses, stop, None)
}

pub(crate) fn router_with_recovery(
    root: PathBuf,
    agents: Agents,
    harnesses: crate::harnesses::Harnesses,
    stop: watch::Receiver<bool>,
    recovery: recovery::RoleRecovery,
) -> Router {
    build_router(root, agents, harnesses, stop, Some(recovery))
}

fn build_router(
    root: PathBuf,
    agents: Agents,
    harnesses: crate::harnesses::Harnesses,
    stop: watch::Receiver<bool>,
    role_recovery: Option<recovery::RoleRecovery>,
) -> Router {
    routes(Service {
        root: Arc::new(root),
        role_recovery,
        agents,
        harnesses,
        stop,
        mutations: Arc::default(),
        active: Arc::default(),
        #[cfg(test)]
        driver: None,
    })
}

fn routes(service: Service) -> Router {
    recovery::routes()
        .route(
            "/v1/projects/{project}/onboarding",
            get(status).post(mutate),
        )
        .route(
            "/v1/missions/{id}/onboarding",
            get(mission_status).post(mission_mutate),
        )
        .with_state(service)
}

fn mission_id(conn: &Connection, project: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT mission_id FROM onboarding_missions WHERE project_id=?",
        [project],
        |row| row.get(0),
    )
    .optional()
}

async fn mission_project(service: &Service, id: String) -> Result<String> {
    let root = service.root.clone();
    blocking(move || {
        let conn = db::open(root.join("host.sqlite3"), db::Policy::Observation)?;
        conn.query_row(
            "SELECT project_id FROM onboarding_missions WHERE mission_id=?",
            [&id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(Error::Unknown)
    })
    .await
}

async fn mission_status(
    State(service): State<Service>,
    RoutePath(id): RoutePath<String>,
) -> Result<Json<Value>> {
    let project = mission_project(&service, id).await?;
    status(State(service), RoutePath(project)).await
}

async fn mission_mutate(
    State(service): State<Service>,
    RoutePath(id): RoutePath<String>,
    Json(action): Json<Action>,
) -> Result<(StatusCode, Json<Value>)> {
    let project = mission_project(&service, id).await?;
    mutate(State(service), RoutePath(project), Json(action)).await
}

fn checkout(conn: &Connection, project: &str) -> Result<GitCheckout> {
    let (path, common): (String, String) = conn
        .query_row(
            "SELECT root_path, common_dir FROM projects WHERE project_id=?",
            [project],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or(Error::Unknown)?;
    let repo =
        crate::projects::git::checkout(std::path::Path::new(&path)).map_err(|_| Error::Conflict)?;
    if repo.root.as_os_str() != path.as_str() || repo.common_dir.as_os_str() != common.as_str() {
        return Err(Error::Conflict);
    }
    Ok(repo)
}

fn load(conn: &Connection, project: &str) -> Result<Option<Session>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT document FROM project_onboarding WHERE project_id=?",
            [project],
            |r| r.get(0),
        )
        .optional()?;
    let mut session: Option<Session> = raw
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(Error::from)?;
    if let Some(session) = &mut session
        && session.state == Phase::Ready
        && session.ready_payload.is_none()
    {
        session.state = Phase::Discussing;
        session.notice = Some("Send a message to review this draft with Code Mode.".into());
    }
    Ok(session)
}

fn save(conn: &Connection, project: &str, session: &Session) -> Result<()> {
    conn.execute(
        "INSERT INTO project_onboarding VALUES (?1,?2) ON CONFLICT(project_id) DO UPDATE SET document=excluded.document",
        (project, serde_json::to_string(session)?),
    )?;
    Ok(())
}

fn publish_reply(conn: &Connection, project: &str, attempt: &str, text: &str) -> Result<()> {
    conn.execute(
        "UPDATE project_onboarding
         SET document=json_set(document, '$.history[#-1].assistant', ?3)
         WHERE project_id=?1 AND json_extract(document, '$.attempt')=?2
           AND json_extract(document, '$.state')='running'",
        rusqlite::params![project, attempt, text],
    )?;
    Ok(())
}

async fn collect_reply(
    mut events: mpsc::Receiver<RunEvent>,
    root: &Arc<PathBuf>,
    project: &str,
    attempt: &str,
) -> (String, bool) {
    let mut text = String::new();
    let mut dirty = false;
    let mut overflow = false;
    let mut flush = tokio::time::interval(Duration::from_millis(200));
    flush.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            event = events.recv() => match event {
                Some(RunEvent::TextDelta(delta)) if !overflow && !delta.is_empty() => {
                    let remaining = MAX_REPLY_BYTES - text.len();
                    overflow = delta.len() > remaining;
                    text.push_str(&delta[..delta.floor_char_boundary(remaining.min(delta.len()))]);
                    dirty = true;
                }
                Some(_) => {}
                None => return (text, overflow),
            },
            _ = flush.tick(), if dirty => {
                let (root, project, active_attempt, snapshot) =
                    (root.clone(), project.to_owned(), attempt.to_owned(), text.clone());
                let result = blocking(move || {
                    let conn = db::open(root.join("host.sqlite3"), db::Policy::Delivery)?;
                    publish_reply(&conn, &project, &active_attempt, &snapshot)
                }).await;
                dirty = result.is_err();
                if dirty {
                    tracing::warn!(event = "onboarding_partial_save_failed", %attempt);
                }
            }
        }
    }
}

async fn status(
    State(service): State<Service>,
    RoutePath(project): RoutePath<String>,
) -> Result<Json<Value>> {
    blocking(move || {
        let conn = db::open(service.root.join("host.sqlite3"), db::Policy::Observation)?;
        let session = load(&conn, &project)?;
        let mission_id = mission_id(&conn, &project)?;
        if let Some(session) = session {
            let mut visible = json!({
                "state": session.state, "attempt": session.attempt, "history": session.history,
                "permission_mode":session.permission_mode,
                "notice": session.notice,"branch":session.branch.trim_start_matches("refs/heads/"),
                "workflow_summary":session.workflow.as_ref().map(|w|w.notes()),
                "dirty_checkout":session.dirty_checkout.as_ref().map(|x|&x.entries),
            });
            if let Some(p) = &session.pending_dirty_commit {
                visible["proposal"]=json!({"id":p.id,"summary":format!("Commit the listed changes in your main checkout with message: {}",p.message),"confirmed":false,"paths":p.notice.entries});
            }
            if let Some(ready)=&session.ready_payload {
                visible["changes"]=ready.diff.snapshot.clone();
                visible["summary"]=json!(ready.summary);
            }
            if let Some(path)=&session.worktree_path && !matches!(session.state,Phase::Done|Phase::Cancelled) {
                let repo=checkout(&conn,&project)?;
                git::identify(&repo,path)?;
            }
            return Ok(Json(json!({"mission_id":mission_id,"session":visible})));
        }
        let repo = checkout(&conn, &project)?;
        let (agents, config) = git::existing_setup(&repo.root)?;
        // Legacy Clients auto-start when the preflight entries are empty.
        // Real dirty evidence is captured at Start, not exposed as a modal.
        let changes = json!({"token":"","entries":[],"can_commit":false});
        Ok(Json(
            json!({"mission_id":mission_id,"session":null,"changes":changes,"has_agents":agents,"has_config":config}),
        ))
    })
    .await
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| Error::Store)?
}

fn insert_mission(conn: &Connection, project: &str, mission: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO onboarding_missions(mission_id,project_id) VALUES(?,?)",
        (mission, project),
    )?;
    Ok(())
}

async fn selected(service: &Service, explicit: Option<AgentSelection>) -> Result<AgentSelection> {
    #[cfg(test)]
    if service.driver.is_some() {
        return Ok(explicit.unwrap_or_else(fixture::selection));
    }
    let prefs = service
        .agents
        .preferences()
        .await
        .map_err(|_| Error::Store)?;
    let selected = explicit
        .or(prefs.default_selection)
        .or(prefs.plan_selection)
        .ok_or(Error::Runtime)?;
    crate::harnesses::roles::codemode_ready(&selected.configuration.agent_id)
        .map_err(|_| Error::Runtime)?;
    service
        .agents
        .validate(selected, true)
        .await
        .map_err(|_| Error::Runtime)
}

async fn project_lock(service: &Service, project: &str) -> tokio::sync::OwnedMutexGuard<()> {
    let lock = {
        let mut mutations = service.mutations.lock().await;
        mutations.retain(|_, lock| lock.strong_count() > 0);
        if let Some(lock) = mutations.get(project).and_then(Weak::upgrade) {
            lock
        } else {
            let lock = Arc::new(Mutex::new(()));
            mutations.insert(project.into(), Arc::downgrade(&lock));
            lock
        }
    };
    lock.lock_owned().await
}

async fn mutate(
    State(service): State<Service>,
    RoutePath(project): RoutePath<String>,
    Json(action): Json<Action>,
) -> Result<(StatusCode, Json<Value>)> {
    if matches!(action, Action::Cancel { .. } | Action::Stop { .. }) {
        // A lost HTTP connection doesn't cancel the stop or reaping work.
        return tokio::spawn(mutate_owned(service, project, action))
            .await
            .map_err(|_| Error::Store)?;
    }
    mutate_owned(service, project, action).await
}

async fn mutate_owned(
    service: Service,
    project: String,
    action: Action,
) -> Result<(StatusCode, Json<Value>)> {
    let selection = match &action {
        Action::Prepare { .. } | Action::Start { .. } => Some(selected(&service, None).await?),
        Action::Message { selection, .. } => Some(selected(&service, selection.clone()).await?),
        _ => None,
    };
    let _mutation = project_lock(&service, &project).await;
    // Stop the caller and wait for the run owner (including helper children)
    // before removing a live worktree. No further turn can start under this lock.
    if let Action::Cancel { attempt } | Action::Stop { attempt } = &action {
        let active = service.active.lock().await.get(&project).cloned();
        if let Some((id, cancel, mut finished)) = active
            && &id == attempt
        {
            // Persist the human stop *before* notifying the owner. A disconnected
            // HTTP waiter or a Host crash must not turn Cancel into a retry.
            let (root, key, id) = (service.root.clone(), project.clone(), id);
            blocking(move || {
                let c = db::open(root.join("host.sqlite3"), db::Policy::Delivery)?;
                c.execute("UPDATE project_onboarding SET document=json_set(document,'$.stop_requested',json('true'))
                    WHERE project_id=? AND json_extract(document,'$.attempt')=?
                      AND json_extract(document,'$.state')='running'", (&key,&id))?;
                Ok(())
            }).await?;
            cancel.send_replace(true);
            finished
                .wait_for(|done| *done)
                .await
                .map_err(|_| Error::Unsettled)?;
        }
    }
    let root = service.root.clone();
    let key = project.clone();
    let (id, next) = blocking(move || {
        let mut conn = db::open(root.join("host.sqlite3"), db::Policy::Delivery)?;
        let repo = checkout(&conn, &key)?;
        let saved = load(&conn, &key)?;
        let existing = mission_id(&conn, &key)?;
        let id = match existing {
            Some(id) => id,
            None if matches!(&action, Action::Prepare { .. }|Action::Start { .. }) => {
                let id = Uuid::new_v4().to_string();
                insert_mission(&conn, &key, &id)?;
                id
            }
            _ => return Err(Error::Unknown),
        };
        let mission = Uuid::parse_str(&id).ok().filter(|parsed| parsed.to_string() == id)
            .ok_or(Error::Conflict)?;
        let path = root.join("onboarding-worktrees").join(&id);
        if let Some(s) = &saved && let Some(p) = &s.worktree_path {
            if p != &path {
                return Err(Error::Conflict);
            }
            if path.try_exists().map_err(|_| Error::Conflict)? && s.worktree_identity.is_some_and(|identity| worktree_identity(&path).ok() != Some(identity)) {
                return Err(Error::Conflict);
            }
        }
        let (mut session, prompt) = match action {
            Action::Prepare { .. } if saved.is_some() => return Ok((id, Next::Idle("prepared"))),
            Action::Start { commit_existing: true, .. } => return Err(Error::Conflict),
            Action::Prepare { permission_mode } | Action::Start { permission_mode, .. } => {
                if saved.is_some() {
                    return Err(Error::Conflict);
                }
                let mut session = start_session(&repo, &path)?;
                session.permission_mode = permission_mode.unwrap_or_else(default_permission_mode);
                (session, prompts::onboarding_kickoff().to_owned())
            }
            Action::Message { text, .. } => {
                let mut s = saved.ok_or(Error::Conflict)?;
                let unsettled_tools: bool = conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM codemode_pending_approvals
                     WHERE scope='onboarding' AND conversation_id=?1 AND status='pending')
                     OR EXISTS(SELECT 1 FROM codemode_runs
                     WHERE scope='onboarding' AND conversation_id=?1 AND status='running')",
                    [&id], |r| r.get(0),
                )?;
                if unsettled_tools {
                    return Err(Error::Unsettled);
                }
                if s.pending_dirty_commit.as_ref().is_some_and(|p| p.authorized_oid.is_some()) || s.integration_oid.is_some()
                    || !matches!(s.state, Phase::Ready|Phase::Discussing|Phase::Failed) {
                    return Err(Error::Conflict);
                }
                if text.trim().is_empty() || text.len() > 8192 {
                    return Err(Error::Invalid);
                }
                // Legacy drafts must never be silently replaced. Older confirmed
                // reviews point at a differently named worktree; require recovery.
                if s.worktree_path.is_none() {
                    let old: bool = conn.query_row("SELECT coalesce(json_extract(document,'$.review.confirmed'),0) FROM project_onboarding WHERE project_id=?", [&key], |r| r.get(0))?;
                    if old || s.base_commit.as_ref().is_some_and(|b|!b.is_empty() && b != &repo.commit) || s.branch != git::branch(&repo)? {
                        return Err(Error::Conflict);
                    }
                    s.base_commit = Some(git::create_worktree(&repo, &path)?);
                    s.worktree_path = Some(path.clone());
                    s.worktree_identity = Some(worktree_identity(&path)?);
                }
                // A new picker choice is not a rejection or approval. Retain the
                // staged proposal and review evidence; only a fresh ready tool
                // decision can make Complete actionable for the new attempt.
                // Recovery fences govern replay. For a new message after an
                // interrupted turn, start from completed exchanges and the
                // saved draft without reopening an ambiguous provider session.
                let legacy_unknown = s.state == Phase::Failed && s.admission.is_none()
                    && (s.recovery.as_ref().is_some_and(|e| e.witness.is_none())
                        || s.notice.as_deref() == Some("Host restarted. Send a message to continue."));
                if s.uncertain_dispatch || s.restart_interrupted || s.stop_requested || legacy_unknown {
                    s.position = None;
                    s.native_checkpoint = None;
                    s.pi_checkpoint = None;
                    s.uncertain_dispatch = false;
                }
                (s, text)
            }
            Action::SetPermissionMode { attempt, permission_mode } => {
                let mut s = saved.ok_or(Error::Conflict)?;
                if s.attempt != attempt || s.integration_oid.is_some()
                    || !matches!(s.state, Phase::Ready | Phase::Discussing | Phase::Failed) {
                    return Err(Error::Conflict);
                }
                s.permission_mode = permission_mode;
                save(&conn, &key, &s)?;
                return Ok((id, Next::Idle("permission_mode_saved")));
            }
            Action::Confirm { proposal_id } => {
                let mut s = saved.ok_or(Error::Conflict)?;
                confirm(&conn, &key, &repo, &path, &mut s, &proposal_id)?;
                return Ok((id, Next::Idle("confirmed")));
            }
            Action::Reject { proposal_id } => {
                let mut s = saved.ok_or(Error::Conflict)?;
                let p = s.pending_dirty_commit.as_ref().ok_or(Error::Conflict)?;
                if p.id != proposal_id || p.authorized_oid.is_some() || s.state != Phase::Discussing {
                    return Err(Error::Conflict);
                }
                s.pending_dirty_commit = None;
                s.notice = Some("Existing checkout changes were left untouched.".into());
                save(&conn, &key, &s)?;
                return Ok((id, Next::Idle("rejected")));
            }
            Action::Complete { attempt } => {
                let mut s = saved.ok_or(Error::Conflict)?;
                if s.attempt != attempt {
                    return Err(Error::Conflict);
                }
                complete(&mut conn, &root, &key, &repo, &path, &mut s)?;
                return Ok((id, Next::Idle("complete")));
            }
            Action::Cancel { attempt } => {
                let mut s = saved.ok_or(Error::Conflict)?;
                if s.attempt != attempt || s.state == Phase::Done || s.integration_oid.is_some() || s.pending_dirty_commit.as_ref().and_then(|p| p.authorized_oid.as_deref()).is_some_and(|oid| oid != repo.commit) {
                    return Err(Error::Conflict);
                }
                if s.state == Phase::Cancelled && s.worktree_path.is_none() {
                    return Ok((id, Next::Idle("cancelled")));
                }
                if s.worktree_path.as_ref() != Some(&path) {
                    return Err(Error::Conflict);
                }
                s.state = Phase::Cancelled;
                s.ready_payload = None;
                s.pending_dirty_commit = None;
                save(&conn, &key, &s)?;
                cleanup(&conn, &key, &repo, &path, &mut s)?;
                return Ok((id, Next::Idle("cancelled")));
            }
            Action::Stop { attempt } => {
                let s = saved.ok_or(Error::Conflict)?;
                if s.attempt != attempt || s.state == Phase::Running
                    || s.stop_requested || s.uncertain_dispatch || s.restart_interrupted {
                    return Err(Error::Unsettled);
                }
                return Ok((id, Next::Idle("stopped")));
            }
        };
        let next = prepare_turn(&conn, &root, &key, mission, path, repo, &mut session, selection.ok_or(Error::Runtime)?, prompt, false)?;
        save(&conn, &key, &session)?;
        Ok((id, next))
    }).await?;
    match next {
        Next::Idle(status) => Ok((
            StatusCode::OK,
            Json(json!({"status": status, "mission_id": id })),
        )),
        Next::Run(request, turn) => {
            launch(service, project, id.clone(), *request, *turn).await;
            Ok((
                StatusCode::ACCEPTED,
                Json(json!({"status": "running", "mission_id": id })),
            ))
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn prepare_turn(
    conn: &Connection,
    root: &std::path::Path,
    key: &str,
    mission: Uuid,
    path: PathBuf,
    repo: GitCheckout,
    session: &mut Session,
    selection: AgentSelection,
    prompt: String,
    continuation: bool,
) -> Result<Next> {
    let base = session.base_commit.clone().ok_or(Error::Conflict)?;
    if git::identify(&repo, &path)?.commit != base {
        return Err(Error::Conflict);
    }
    let dirty = git::changes(&repo)?;
    let checkout_ids = codemode::CheckoutIds::read(&repo, &path)?;
    let dirty_context = session::main_context(&git::branch(&repo)?, &repo.commit, &base, &dirty);
    let skills = workflow_skills::round(conn, root)
        .map_or_else(|| "No enabled managed skills.".into(), |(_, text)| text);
    let mut other_roots = conn
        .prepare("SELECT root_path FROM projects ORDER BY project_id")?
        .query_map([], |r| r.get::<_, String>(0).map(PathBuf::from))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    other_roots.sort();
    let name = project_name(conn, key)?;
    let home_dir = std::env::var_os("HOME").map(PathBuf::from);
    let agent = selection.configuration.agent_id.as_str();
    let cwd = match agent {
        "pi" => crate::harnesses::toolkits::codemode::port::onboarding_pi_cwd(root, mission),
        "codex" | "mistral-vibe" => root.join(format!("onboarding-{agent}-{mission}")),
        _ => return Err(Error::Runtime),
    };
    let current_row = if continuation { 1 } else { 0 };
    let incomplete = session
        .history
        .iter()
        .take(session.history.len().saturating_sub(current_row))
        .filter(|e| e.completed != Some(true))
        .count();
    let context = session::prompt_context(session, key, &name, dirty_context, incomplete);
    let authority = json!({
        "v":1, "role":"onboarding", "mission":mission.to_string(), "project":key, "name":name, "home":home_dir, "main":repo.root,
        "common":repo.common_dir, "main_identity":checkout_ids.main,
        "common_identity":checkout_ids.common,
        "branch":session.branch, "base":base, "worktree":path, "worktree_identity":checkout_ids.draft,
        "other_roots":other_roots, "mode":session.permission_mode,
        "workflow":session.workflow, "draft_skills":session.draft_workflow_skills,
    });
    let native = session::Prepared::new(
        session,
        mission,
        &selection,
        authority,
        context,
        continuation,
    )?;
    // A stored legacy checkpoint without verified coverage is never reopened.
    // Superseding an ordinary exchange may drop an inapplicable Pi seal, but
    // explicit recovery must match the original document and seal unmodified.
    if continuation
        && session.pi_checkpoint.as_ref().is_some_and(|cp| {
            native.plan.previous.is_none() || cp.runtime.as_deref() == Some("pi-native-rpc-v1")
        })
    {
        return Err(Error::Conflict);
    }
    if !continuation {
        session.dispatch_binding = None;
    }
    if !continuation && native.plan.previous.is_none() {
        session.pi_checkpoint = None;
    }
    let admission = session::rev(&serde_json::to_vec(&json!([
        native.position,
        skills,
        selection,
        prompts::onboarding_standing()
    ]))?);
    if continuation
        && session
            .admission
            .as_ref()
            .is_some_and(|old| old != &admission)
    {
        return Err(Error::Conflict);
    }
    let seal = recovery::Seal::capture(session, &repo, &path, &dirty, &selection);
    if continuation
        && session
            .recovery
            .as_ref()
            .and_then(|e| e.seal.as_ref())
            .is_none_or(|old| Some(old) != seal.as_ref())
    {
        return Err(Error::Conflict);
    }
    session.dirty_checkout = (!dirty.entries.is_empty()).then_some(dirty);
    session.admission = Some(admission);
    let attempt = Uuid::new_v4().to_string();
    use std::os::unix::fs::DirBuilderExt;
    match fs::DirBuilder::new().mode(0o700).create(&cwd) {
        Ok(()) => (),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(_) => return Err(Error::Store),
    }
    crate::harnesses::roles::private_empty(&cwd).map_err(|_| Error::Conflict)?;
    let history = session::history(session);
    let policy = Arc::new(crate::harnesses::toolkits::workspace::paths::PathPolicy {
        role: codemode::ROLE,
        host_data_dir: root.to_owned(),
        home_dir,
        projects: vec![crate::harnesses::toolkits::workspace::paths::ProjectMount {
            project_id: key.to_owned(),
            name,
            worktree_root: path,
            pinned_commit: None,
        }],
        other_registered_project_roots: other_roots,
        allowed_external_roots: None,
    });
    let turn = Turn {
        checkout_ids,
        continuation,
        permission_mode: session.permission_mode,
        draft_workflow_skills: session.draft_workflow_skills.clone(),
        repo,
        base,
        branch: session.branch.clone(),
        policy,
        native,
    };
    session.attempt = attempt.clone();
    session.state = Phase::Running;
    session.notice = None;
    session.restart_interrupted = false;
    session.stop_requested = false;
    session.recovery = Some(recovery::Evidence::armed(seal));
    if continuation {
        let entry = session.history.last_mut().ok_or(Error::Conflict)?;
        entry.continuation_ids.push(attempt.clone());
    } else {
        session.history.push(Exchange {
            continuation_ids: vec![],
            turn_id: Some(attempt.clone()),
            selection: Some(selection.clone()),
            completed: Some(false),
            user: prompt.clone(),
            assistant: String::new(),
        });
    }
    let request = RunRequest {
        attempt_id: attempt,
        selection,
        data_dir: root.to_owned(),
        cwd,
        purpose: RunPurpose::Onboarding,
        instructions: prompts::onboarding_turn(&skills),
        history,
        prompt,
    };
    Ok(Next::Run(Box::new(request), Box::new(turn)))
}

async fn launch(
    service: Service,
    project: String,
    mission: String,
    request: RunRequest,
    turn: Turn,
) {
    service.harnesses.warm_indexes(&turn.policy.projects);
    let (cancel, rx) = watch::channel(*service.stop.borrow());
    let (done, finished) = watch::channel(false);
    service.active.lock().await.insert(
        project.clone(),
        (request.attempt_id.clone(), cancel.clone(), finished),
    );

    let mut stop = service.stop.clone();
    tokio::spawn(async move {
        let f = run(&service, &project, &mission, request, turn, rx);
        tokio::pin!(f);
        tokio::select! {
            _ = &mut f => (),
            _ = async {
                let _ = stop.wait_for(|v|*v).await;
            } => { cancel.send_replace(true);
                f.await;
            }
        }
        let mut active = service.active.lock().await;
        if active
            .get(&project)
            .is_some_and(|(_, sender, _)| sender.same_channel(&cancel))
        {
            active.remove(&project);
        }
        done.send_replace(true);
    });
}

fn project_name(conn: &Connection, key: &str) -> Result<String> {
    Ok(
        conn.query_row("SELECT name FROM projects WHERE project_id=?", [key], |r| {
            r.get(0)
        })?,
    )
}

fn worktree_identity(path: &std::path::Path) -> Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let m = fs::symlink_metadata(path).map_err(|_| Error::Conflict)?;
    if !m.is_dir() {
        return Err(Error::Conflict);
    }
    Ok((m.dev(), m.ino()))
}

fn cleanup(
    conn: &Connection,
    key: &str,
    repo: &GitCheckout,
    path: &std::path::Path,
    s: &mut Session,
) -> Result<()> {
    if s.worktree_path.is_none() {
        return Ok(());
    }
    if s.worktree_path.as_deref() != Some(path) {
        return Err(Error::Conflict);
    }
    if path.try_exists().map_err(|_| Error::Conflict)?
        && s.worktree_identity != Some(worktree_identity(path)?)
    {
        return Err(Error::Conflict);
    }
    git::remove_worktree(repo, path)?;
    s.worktree_path = None;
    s.worktree_identity = None;
    save(conn, key, s)
}

fn default_permission_mode() -> PermissionMode {
    PermissionMode::AcceptEdits
}

fn start_session(repo: &GitCheckout, path: &std::path::Path) -> Result<Session> {
    let branch = git::branch(repo)?;
    let dirty = git::changes(repo)?;
    let base = git::create_worktree(repo, path)?;
    Ok(Session {
        permission_mode: default_permission_mode(),
        branch,
        attempt: String::new(),
        state: Phase::Discussing,
        history: vec![],
        recovery: None,
        restart_interrupted: false,
        stop_requested: false,
        pi_checkpoint: None,
        native_checkpoint: None,
        position: None,
        catalog_revision: None,
        admission: None,
        dispatch_binding: None,
        continuity: Default::default(),
        uncertain_dispatch: false,
        worktree_path: Some(path.into()),
        worktree_identity: Some(worktree_identity(path)?),
        base_commit: Some(base),
        dirty_checkout: (!dirty.entries.is_empty()).then_some(dirty),
        pending_dirty_commit: None,
        confirmed_dirty_commit: None,
        ready_payload: None,
        draft_workflow_skills: None,
        integration_oid: None,
        integration_base: None,
        notice: None,
        workflow: None,
    })
}

fn confirm(
    conn: &Connection,
    key: &str,
    repo: &GitCheckout,
    path: &std::path::Path,
    s: &mut Session,
    id: &str,
) -> Result<()> {
    if s.confirmed_dirty_commit
        .as_ref()
        .is_some_and(|(proposal, _)| proposal == id)
    {
        return Ok(());
    }
    if s.state != Phase::Discussing
        || s.worktree_path.as_deref() != Some(path)
        || git::branch(repo)? != s.branch
    {
        return Err(Error::Conflict);
    }
    let base = s.base_commit.clone().ok_or(Error::Conflict)?;
    let p = s
        .pending_dirty_commit
        .as_ref()
        .filter(|p| p.id == id)
        .cloned()
        .ok_or(Error::Conflict)?;
    let target = match p.authorized_oid {
        Some(oid) => oid,
        None => {
            // Refuse before committing if any isolated draft bytes would be displaced.
            if repo.commit != base
                || git::identify(repo, path)?.commit != base
                || !git::pristine(path)?
            {
                return Err(Error::Conflict);
            }
            let oid = git::dirty_candidate(repo, &p.notice.token, &p.message)?;
            s.pending_dirty_commit
                .as_mut()
                .ok_or(Error::Conflict)?
                .authorized_oid = Some(oid.clone());
            save(conn, key, s)?;
            oid
        }
    };
    git::commit_main_checkout_changes(repo, path, &s.branch, &base, &p.notice.token, &target)?;
    if let Err(e) = git::repin_worktree(repo, path, &base, &target) {
        s.notice = Some("Your confirmed main-checkout commit succeeded. The draft could not be repinned without affecting local edits. Resolve those edits and retry confirmation, or cancel the isolated draft.".into());
        save(conn, key, s)?;
        return Err(e);
    }
    s.confirmed_dirty_commit = Some((id.to_owned(), target.clone()));
    s.base_commit = Some(target);
    s.pending_dirty_commit = None;
    s.dirty_checkout = None;
    s.notice = Some(format!(
        "Committed the confirmed existing changes: {}",
        p.message
    ));
    save(conn, key, s)
}

fn complete(
    conn: &mut Connection,
    root: &std::path::Path,
    key: &str,
    repo: &GitCheckout,
    path: &std::path::Path,
    s: &mut Session,
) -> Result<()> {
    if s.state == Phase::Done {
        return cleanup(conn, key, repo, path, s);
    }
    if s.state != Phase::Ready || s.worktree_path.as_deref() != Some(path) {
        return Err(Error::Conflict);
    }
    let base = s.base_commit.clone().ok_or(Error::Conflict)?;
    let ready = s.ready_payload.clone().ok_or(Error::Conflict)?;
    let workflow = ready
        .workflow_skills
        .as_ref()
        .map(|n| workflow_skills::select(conn, root, n).map_err(|_| Error::Conflict))
        .transpose()?;
    if workflow.as_ref().map(serde_json::to_value).transpose()? != ready.workflow {
        return Err(Error::Conflict);
    }
    if !ready.diff.has_changes && !ready.allow_no_changes {
        return Err(Error::Conflict);
    }
    if git::identify(repo, path)?.commit != base || git::branch(repo)? != s.branch {
        return Err(Error::Conflict);
    }
    let (expected_head, target) = match &s.integration_oid {
        Some(oid) => (
            s.integration_base.clone().unwrap_or_else(|| base.clone()),
            oid.clone(),
        ),
        None => {
            if git::worktree_diff(path, &base)? != ready.diff {
                return Err(Error::Conflict);
            }
            let oid = git::completion_candidate(repo, &base, &ready.diff)?;
            s.integration_base = Some(repo.commit.clone());
            s.integration_oid = Some(oid.clone());
            save(conn, key, s)?;
            (repo.commit.clone(), oid)
        }
    };
    if let Err(e) = git::commit_and_integrate_worktree(
        repo,
        path,
        &base,
        &s.branch,
        &ready.diff,
        &expected_head,
        &target,
    ) {
        // A known non-integration may be revised or cancelled. Uncertain outcomes keep their journal.
        if crate::projects::git::checkout(&repo.root).is_ok_and(|r| {
            r.commit == expected_head && git::branch(&r).is_ok_and(|b| b == s.branch)
        }) {
            s.integration_base = None;
            s.integration_oid = None;
            save(conn, key, s)?;
        }
        return Err(e);
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut names = std::collections::BTreeSet::new();
    for name in ready.workflow_skills.iter().flatten().flatten() {
        names.insert(name);
    }
    db::codemode::insert_onboarding_notification(
        &tx,
        &db::codemode::OnboardingNotification {
            notification_id: s.attempt.clone(),
            project_id: key.into(),
            project_name: project_name(&tx, key)?,
            root_path: repo.root.to_str().ok_or(Error::Conflict)?.into(),
            branch: s.branch.trim_start_matches("refs/heads/").into(),
            commit_oid: target,
            summary: ready.summary,
            captain_handoff: ready.captain_handoff,
            changed_files: ready.diff.changed_files.iter().map(|p| json!(p)).collect(),
            scripts: ready.scripts,
            workflow_skills: names.into_iter().map(|n| json!(n)).collect(),
            created_ms: db::activity::now(),
        },
    )?;
    if workflow.is_some() {
        s.workflow = workflow;
    }
    s.state = Phase::Done;
    save(&tx, key, s)?;
    tx.commit()?;
    cleanup(conn, key, repo, path, s)
}

async fn run(
    service: &Service,
    key: &str,
    mission: &str,
    mut request: RunRequest,
    mut turn: Turn,
    stop: watch::Receiver<bool>,
) {
    use crate::harnesses::toolkits::codemode::{
        port::{codemode_port_with_session, render_turn_instructions},
        supervisor::Supervisor,
    };
    let cwd = request.cwd.clone();
    let attempt = request.attempt_id.clone();
    let kickoff = request.prompt == prompts::onboarding_kickoff();
    let inspected_repo = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let decision = Arc::new(std::sync::OnceLock::new());
    let review_rejection = Arc::new(std::sync::Mutex::new(None));
    #[cfg(test)]
    let supervisor = match &service.driver {
        Some(driver) => Supervisor::with_helper_bin(&service.root, &driver.helper),
        None => Supervisor::new(&service.root),
    };
    #[cfg(not(test))]
    let supervisor = Supervisor::new(&service.root);
    let mut failure = None;
    let helper_available = supervisor.is_ok();
    // Checked again after durable admission; no provider, bridge, or helper
    // is entered until the exact scope/selection and prior exchange still match.
    let gate = !turn.continuation
        || recovery::dispatchable(service, key, mission, &attempt, &request.selection).await;
    let (reply, text) = if !gate {
        (
            Err("The recovery selection or worktree changed before dispatch."),
            String::new(),
        )
    } else {
        match supervisor {
            Err(_) => (
                Err(
                    "The trusted Code Mode helper is unavailable. Install it beside the Host and retry.",
                ),
                String::new(),
            ),
            Ok(supervisor) => {
                let domain = codemode::OnboardingDispatcher {
                    permission_mode: turn.permission_mode,
                    draft_workflow_skills: turn.draft_workflow_skills,
                    host: service.harnesses.clone(),
                    supervisor,
                    mission: mission.into(),
                    turn: attempt.clone(),
                    selection: request.selection.clone(),
                    policy: turn.policy,
                    repo: turn.repo,
                    checkout_ids: turn.checkout_ids,
                    base: turn.base,
                    branch: turn.branch,
                    decision: decision.clone(),
                    inspected_repo: inspected_repo.clone(),
                    review_rejection: review_rejection.clone(),
                };
                let config = domain.config();
                request.instructions = prompts::onboarding_codemode_turn(
                    &request.instructions,
                    &render_turn_instructions(&config, "sakti_codemode"),
                );
                let catalog = json!({
                    "descriptor": config.descriptor_description(),
                    "domain": config.domain.as_ref().map(|d| d.names(config.policy.role)),
                });
                let catalog = catalog.to_string();
                turn.native.configure(&request.instructions, &catalog);
                // Bind the exact rendered authority before any bridge is started.
                // A post-claim scope drift or user stop cannot activate the provider.
                let binding = session::rev(
                    &serde_json::to_vec(&(
                        &turn.native.position,
                        &catalog,
                        turn.native.plan.previous.as_ref().map(|cp| &cp.session_id),
                    ))
                    .expect("fixed serializable fields"),
                );
                let (root_dir, project_id, attempt_id) =
                    (service.root.clone(), key.to_owned(), attempt.clone());
                let may_offer = blocking(move || {
                    let c = db::open(root_dir.join("host.sqlite3"), db::Policy::Delivery)?;
                    Ok(c.execute("UPDATE project_onboarding SET document=json_set(document,'$.dispatch_binding',?3)
                        WHERE project_id=?1 AND json_extract(document,'$.attempt')=?2
                        AND json_extract(document,'$.state')='running'
                        AND COALESCE(json_extract(document,'$.stop_requested'),0)=0
                        AND (json_extract(document,'$.dispatch_binding') IS NULL
                            OR json_extract(document,'$.dispatch_binding')=?3)",
                        (&project_id,&attempt_id,&binding))? == 1)
                }).await.unwrap_or(false);
                let port = if !may_offer {
                    crate::harnesses::toolkits::codemode::port::unavailable()
                } else {
                    #[cfg(test)]
                    let p = if let Some(driver) = &service.driver {
                        driver.port(config, turn.native.plan.clone())
                    } else {
                        codemode_port_with_session(
                            &service.harnesses,
                            &attempt,
                            request.selection.clone(),
                            config,
                            Some(turn.native.plan.clone()),
                        )
                    };
                    #[cfg(not(test))]
                    let p = codemode_port_with_session(
                        &service.harnesses,
                        &attempt,
                        request.selection.clone(),
                        config,
                        Some(turn.native.plan.clone()),
                    );
                    p
                };
                let (send, receive) = mpsc::channel(16);
                let (result, (text, overflow)) = tokio::join!(
                    port(request, send, stop.clone()),
                    collect_reply(receive, &service.root, key, &attempt)
                );
                let reply = result.map_err(|e|{
                    failure = Some(e.clone());
                    tracing::warn!(event = "onboarding_codemode_unavailable", %attempt, code = ?e.code);
                    if e.code == sakti_runtime_contract::RunErrorCode::IndexUnavailable {
                        "Could not index the onboarding worktree. Check the checkout and try again."
                    } else {
                        "The selected runtime did not finish a Code Mode turn. Check its policy, credentials and availability."
                    }
                }).and_then(|_| if overflow { Err("Reply too long. Ask for a shorter response.") } else if *stop.borrow() { Err("Onboarding interrupted.") } else { Ok(()) });
                (reply, text)
            }
        }
    };
    let (reply, text) = if kickoff
        && reply.is_ok()
        && (turn.continuation || decision.get().is_none())
        && !inspected_repo.load(std::sync::atomic::Ordering::Acquire)
    {
        tracing::warn!(event = "onboarding_research_missing", %attempt);
        (
            Err(
                "The runtime replied without inspecting the project. Send another message to retry, or switch models before sending.",
            ),
            String::new(),
        )
    } else {
        (reply, text)
    };
    let root = service.root.clone();
    let key = key.to_owned();
    let mission = mission.to_owned();
    let saved = blocking(move || {
        let mut db = db::open(root.join("host.sqlite3"), db::Policy::Delivery)?;
        let conn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut s = load(&conn, &key)?.ok_or(Error::Conflict)?;
        if s.state != Phase::Running || s.attempt != attempt {
            return Err(Error::Conflict);
        }
        if let Some(last) = s.history.last_mut() {
            last.assistant = text;
            last.completed = Some(reply.is_ok());
        }
        match reply {
            Err(_)
                if s.stop_requested
                    && *stop.borrow()
                    && failure.as_ref().is_none_or(|f| {
                        f.code == sakti_runtime_contract::RunErrorCode::Cancelled
                    }) =>
            {
                s.state = Phase::Failed;
                s.position = None;
                s.native_checkpoint = None;
                s.pi_checkpoint = None;
                s.stop_requested = false;
                s.uncertain_dispatch = false;
                s.recovery = None;
                s.admission = None;
                s.ready_payload = None;
                s.notice = Some("Stopped by you. The onboarding draft is saved.".into());
            }
            Err(reason) => {
                s.state = Phase::Failed;
                let witnessed = turn.native.plan.stopped_before_offer.get().cloned();
                s.uncertain_dispatch = failure.as_ref().is_some_and(|f| {
                    f.dispatch == sakti_runtime_contract::DispatchState::Dispatched
                });
                // A known terminal semantic failure without a usable checkpoint
                // may start a new human turn (not an automatic replay).
                let rejected_binding = witnessed.is_none()
                    && failure.as_ref().is_some_and(|f| {
                        matches!(
                            f.code,
                            sakti_runtime_contract::RunErrorCode::AuthRequired
                                | sakti_runtime_contract::RunErrorCode::UnsupportedConfiguration
                                | sakti_runtime_contract::RunErrorCode::PolicyUnsupported
                                | sakti_runtime_contract::RunErrorCode::Protocol
                        )
                    });
                if rejected_binding
                    || s.uncertain_dispatch
                    || (gate && helper_available && failure.is_none())
                {
                    s.position = None;
                }
                if let Some(evidence) = &mut s.recovery {
                    evidence.finish(failure.as_ref(), witnessed, reason);
                    // A semantic refusal, oversized successful response, or human cancellation
                    // isn't an interrupted invocation. Never offer to repeat it.
                    if gate && helper_available && failure.is_none() {
                        s.recovery = None;
                    }
                }
                s.notice = Some(reason.into());
            }
            Ok(()) => {
                s.stop_requested = false;
                s.recovery = None;
                s.uncertain_dispatch = false;
                turn.native.commit(&mut s);
                s.state = Phase::Discussing;
                match decision.get() {
                    Some(_) if s.pending_dirty_commit.is_some() => {
                        // A proposal offered on an earlier turn needs an explicit
                        // confirm/reject. A new model cannot supersede it.
                        s.notice = Some(
                            "Review the existing commit proposal before staging another change."
                                .into(),
                        );
                    }
                    Some(codemode::Decision::Ready(ready)) => {
                        let path = root.join("onboarding-worktrees").join(&mission);
                        let repo = checkout(&conn, &key)?;
                        let base = s.base_commit.as_deref().ok_or(Error::Conflict)?;
                        // Later tools in this same provider turn may have mutated
                        // the draft after ready; never show a stale approval.
                        if git::identify(&repo, &path).is_ok_and(|t| t.commit == base)
                            && git::worktree_diff(&path, base).is_ok_and(|d| d == ready.diff)
                        {
                            s.draft_workflow_skills = ready.workflow_skills.clone();
                            s.ready_payload = Some((**ready).clone());
                            s.state = Phase::Ready;
                        } else {
                            s.notice = Some(
                                "The draft changed after review. Ask to refresh Changes.".into(),
                            );
                        }
                    }
                    Some(codemode::Decision::Dirty(p)) => s.pending_dirty_commit = Some(p.clone()),
                    None => {
                        if let Ok(mut rejection) = review_rejection.lock()
                            && let Some(reason) = rejection.take()
                        {
                            s.notice = Some(format!("Onboarding review rejected. {reason}"));
                        }
                    }
                }
            }
        }
        let _ = fs::remove_dir(cwd);
        save(&conn, &key, &s)?;
        conn.commit()?;
        Ok(())
    })
    .await;
    if saved.is_err() {
        tracing::error!(event = "onboarding_save_failed");
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn onboarding_publishes_partial_replies_before_provider_completion() {
        let directory = tempfile::tempdir().unwrap();
        let root = Arc::new(directory.path().to_owned());
        let conn = Connection::open(root.join("host.sqlite3")).unwrap();
        conn.execute_batch(
            "CREATE TABLE project_onboarding (project_id TEXT PRIMARY KEY, document TEXT NOT NULL);",
        )
        .unwrap();
        let session = serde_json::from_value(json!({
            "branch": "refs/heads/main",
            "attempt": "current",
            "state": "running",
            "history": [
                { "user": "First request", "assistant": "Earlier reply" },
                { "user": "New request", "assistant": "" }
            ],
            "notice": null
        }))
        .unwrap();
        save(&conn, "project", &session).unwrap();

        let (send, events) = mpsc::channel(16);
        let collect = tokio::spawn({
            let root = root.clone();
            async move { collect_reply(events, &root, "project", "current").await }
        });
        for (delta, expected) in [("First", "First"), (" and second", "First and second")] {
            send.send(RunEvent::TextDelta(delta.into())).await.unwrap();
            tokio::time::timeout(Duration::from_secs(3), async {
                loop {
                    let session = load(&conn, "project").unwrap().unwrap();
                    assert_eq!(session.state, Phase::Running);
                    assert_eq!(session.history[0].assistant, "Earlier reply");
                    if session.history[1].assistant == expected {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("partial reply should be visible while the provider is still running");
        }
        publish_reply(&conn, "project", "previous", "Stale reply").unwrap();
        assert_eq!(
            load(&conn, "project").unwrap().unwrap().history[1].assistant,
            "First and second"
        );
        drop(send);
        assert_eq!(collect.await.unwrap(), ("First and second".into(), false));
    }
}
