//! Conversational Project setup with a reviewed worktree and local integration.
mod git;

use axum::{
    Json, Router,
    extract::{Path as RoutePath, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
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
    projects::{git::GitCheckout, workflow_skills},
};

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
enum Error {
    Unknown,
    Invalid,
    Conflict,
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
            Self::Unknown => (StatusCode::NOT_FOUND, "Project not found."),
            Self::Invalid => (StatusCode::BAD_REQUEST, "Invalid onboarding request."),
            Self::Conflict => (
                StatusCode::CONFLICT,
                "The checkout or review changed. Check the Project before trying again.",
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

#[derive(Clone)]
struct Service {
    root: Arc<PathBuf>,
    agents: Agents,
    harnesses: crate::harnesses::Harnesses,
    stop: watch::Receiver<bool>,
    mutations: Arc<Mutex<HashMap<String, Weak<Mutex<()>>>>>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    path: String,
    #[serde(deserialize_with = "nullable_content")]
    content: Option<String>,
}
fn nullable_content<'de, D: serde::Deserializer<'de>>(
    value: D,
) -> std::result::Result<Option<String>, D::Error> {
    Option::deserialize(value)
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    summary: String,
    edits: Vec<Edit>,
    workflow: Option<[Vec<String>; 4]>,
}

impl Proposal {
    fn valid(&self) -> bool {
        let mut seen = std::collections::HashSet::new();
        !self.summary.trim().is_empty()
            && self.summary.len() <= 8192
            && self.edits.len() <= 16
            && self.edits.iter().all(|edit| {
                let path = edit.path.as_str();
                let reference = path
                    .strip_prefix(".sakti/reference/")
                    .is_some_and(|rest| !rest.contains('/'));
                let markdown = path.ends_with(".md") && (!path.contains('/') || reference);
                git::relative(path)
                    && seen.insert(path)
                    && (markdown || path == git::CONFIG)
                    && edit
                        .content
                        .as_ref()
                        .is_none_or(|text| !text.contains('\0') && text.len() <= 24 * 1024)
                    && (path != git::CONFIG
                        || edit.content.as_ref().is_some_and(|text| {
                            serde_json::from_str::<crate::projects::settings::Settings>(text)
                                .is_ok_and(|config| config.valid())
                        }))
            })
    }
}

#[derive(Debug, Deserialize, Serialize)]
struct Review {
    id: String,
    proposal: Proposal,
    confirmed: bool,
    diff: Option<Value>,
    #[serde(default)]
    workflow: Option<workflow_skills::Workflow>,
}

#[derive(Debug, Deserialize, Serialize)]
struct Exchange {
    user: String,
    assistant: String,
}

#[derive(Debug, Deserialize, Serialize)]
struct Session {
    branch: String,
    attempt: String,
    state: Phase,
    history: Vec<Exchange>,
    #[serde(default)]
    baseline: String,
    #[serde(default)]
    review: Option<Review>,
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
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Prepare,
    Start {
        token: String,
        commit_existing: bool,
    },
    Message {
        text: String,
    },
    Confirm {
        proposal_id: String,
    },
    Complete {
        attempt: String,
    },
}

enum Next {
    Prepared,
    Complete,
    Run(Box<RunRequest>, GitCheckout, Turn),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Turn {
    Research,
    Discuss,
    Ready,
}

const INITIAL: &str = "Investigate this Project and tell me what you learned. Ask whether your understanding is correct.";
const CONFIRMED: &str = "I confirm the exact setup proposal shown in chat. Check the prepared changes and call onboarding_ready.";
const MAX_REPLY_BYTES: usize = 32 * 1024;

pub(crate) fn router(
    root: PathBuf,
    agents: Agents,
    harnesses: crate::harnesses::Harnesses,
    stop: watch::Receiver<bool>,
) -> Router {
    Router::new()
        .route(
            "/v1/projects/{project}/onboarding",
            get(status).post(mutate),
        )
        .route(
            "/v1/missions/{id}/onboarding",
            get(mission_status).post(mission_mutate),
        )
        .with_state(Service {
            root: Arc::new(root),
            agents,
            harnesses,
            stop,
            mutations: Arc::default(),
        })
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
        && session.review.is_none()
    {
        session.state = Phase::Discussing;
        session.notice = Some("Discuss the setup again to create a reviewable proposal.".into());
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
            let mut visible = serde_json::to_value(&session)?;
            if let Some(fields) = visible.as_object_mut() {
                fields.remove("review");
                fields.remove("baseline");
                fields.remove("workflow");
            }
            visible["workflow_summary"] = json!(session.workflow.as_ref().map(|w| w.notes()));
            visible["branch"] = json!(session.branch.trim_start_matches("refs/heads/"));
            if let Some(review) = &session.review {
                visible["proposal"] = json!({
                    "id": review.id, "summary": review.proposal.summary, "confirmed": review.confirmed,
                    "paths": review.proposal.edits.iter().map(|edit| &edit.path).collect::<Vec<_>>(),
                    "workflow_summary": review.workflow.as_ref().map(|workflow| workflow.notes()),
                });
                if let Some(diff) = &review.diff {
                    visible["changes"] = json!(diff);
                }
            }
            return Ok(Json(json!({"mission_id":mission_id,"session":visible})));
        }
        let repo = checkout(&conn, &project)?;
        let (agents, config) = git::existing_setup(&repo.root)?;
        let changes = git::changes(&repo)?;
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

async fn mutate(
    State(service): State<Service>,
    RoutePath(project): RoutePath<String>,
    Json(action): Json<Action>,
) -> Result<(StatusCode, Json<Value>)> {
    let selection = if matches!(action, Action::Complete { .. }) {
        None
    } else {
        let preferences = service
            .agents
            .preferences()
            .await
            .map_err(|_| Error::Store)?;
        let selected = match action {
            Action::Message { .. } => preferences.default_selection.or(preferences.plan_selection),
            _ => preferences.default_selection,
        }
        .ok_or(Error::Runtime)?;
        Some(
            service
                .agents
                .validate(selected, true)
                .await
                .map_err(|_| Error::Runtime)?,
        )
    };
    let lock = {
        let mut mutations = service.mutations.lock().await;
        mutations.retain(|_, lock| lock.strong_count() > 0);
        if let Some(lock) = mutations.get(&project).and_then(Weak::upgrade) {
            lock
        } else {
            let lock = Arc::new(Mutex::new(()));
            mutations.insert(project.clone(), Arc::downgrade(&lock));
            lock
        }
    };
    let mutation = lock.lock_owned().await;
    let root = service.root.clone();
    let key = project.clone();
    let request = blocking(move || {
        let _mutation = mutation;
        let mut conn = db::open(root.join("host.sqlite3"), db::Policy::Delivery)?;
        let repo = checkout(&conn, &key)?;
        let saved = load(&conn, &key)?;
        let current_branch = git::branch(&repo)?;
        let existing = mission_id(&conn, &key)?;
        let id = match &existing {
            Some(id) => id.clone(),
            None if matches!(action, Action::Prepare | Action::Start { .. }) => Uuid::new_v4().to_string(),
            None => return Err(Error::Unknown),
        };
        let (mut session, prompt, turn) = match action {
            Action::Prepare => {
                if existing.is_none() {
                    insert_mission(&conn, &key, &id)?;
                }
                return Ok((id,Next::Prepared));
            }
            Action::Complete { attempt } => {
                let mut session = saved.ok_or(Error::Conflict)?;
                if session.attempt == attempt && session.state == Phase::Done {
                    return Ok((id,Next::Complete));
                }
                if session.attempt != attempt || session.state != Phase::Ready {
                    return Err(Error::Conflict);
                }
                let review = session.review.as_ref().filter(|review| review.confirmed).ok_or(Error::Conflict)?;
                review.validate_skills(&conn, &root)?;
                let diff = review.diff.as_ref().ok_or(Error::Conflict)?;
                let tree = git::identify(&repo, &worktree_path(&root, &id, review))?;
                git::complete(&repo, &tree, &session.branch, &session.baseline, &review.proposal.edits, diff)?;
                if let Some(workflow) = session.review.as_mut().and_then(|review| review.workflow.take()) {
                    session.workflow = Some(workflow);
                }
                session.state = Phase::Done;
                save(&conn, &key, &session)?;
                return Ok((id,Next::Complete));
            }
            Action::Start { token, commit_existing } => {
                if saved.is_some() {
                    return Err(Error::Conflict);
                }
                let changes = git::changes(&repo)?;
                if changes.token != token
                    || (commit_existing && (!changes.can_commit || changes.entries.is_empty()))
                {
                    return Err(Error::Conflict);
                }
                if commit_existing {
                    git::commit_existing(&repo.root)?;
                }
                let session = Session {
                    branch: current_branch,
                    attempt: String::new(),
                    state: Phase::Running,
                    history: Vec::new(),
                    baseline: checkout(&conn, &key)?.commit,
                    review: None,
                    notice: None,
                    workflow: None,
                };
                (session, INITIAL.to_owned(), Turn::Research)
            }
            Action::Confirm { proposal_id } => {
                let mut session = saved.ok_or(Error::Conflict)?;
                if session.branch != current_branch || session.baseline != repo.commit
                    || !matches!(session.state, Phase::Discussing | Phase::Failed)
                {
                    return Err(Error::Conflict);
                }
                let review = session.review.as_mut().filter(|review| review.id == proposal_id).ok_or(Error::Conflict)?;
                review.validate_skills(&conn, &root)?;
                let path = worktree_path(&root, &id, review);
                if !review.confirmed {
                    fs::create_dir_all(path.parent().ok_or(Error::Store)?).map_err(|_| Error::Store)?;
                    git::worktree(&repo, &path)?;
                    let tree = git::identify(&repo, &path)?;
                    git::materialize(&tree, &session.baseline, &review.proposal.edits)?;
                    review.confirmed = true;
                }
                (session, CONFIRMED.to_owned(), Turn::Ready)
            }
            Action::Message { text } => {
                let mut session = saved.ok_or(Error::Conflict)?;
                if session.branch != current_branch || matches!(session.state, Phase::Running | Phase::Done) {
                    return Err(Error::Conflict);
                }
                if text.trim().is_empty() || text.len() > 8192 {
                    return Err(Error::Invalid);
                }
                if session.baseline.is_empty() {
                    session.baseline.clone_from(&repo.commit);
                }
                session.review = None;
                let turn = if session.history.len() < 2 { Turn::Research } else { Turn::Discuss };
                (session, text, turn)
            }
        };
        let mut pinned = repo;
        pinned.commit.clone_from(&session.baseline);
        let skills = workflow_skills::round(&conn, &root).map_or_else(
            || "No enabled managed skills are available.".to_owned(),
            |(_, text)| text,
        );
        let attempt = Uuid::new_v4().to_string();
        let cwd = root.join(format!("onboarding-{attempt}"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&cwd)
                .map_err(|_| Error::Store)?;
        }
        let mut history: Vec<_> = session
            .history
            .iter()
            .rev()
            .scan(0, |bytes, turn| {
                *bytes += turn.user.len() + turn.assistant.len();
                (*bytes <= 64 * 1024).then(|| ContextExchange {
                    user: turn.user.clone(),
                    assistant: turn.assistant.clone(),
                })
            })
            .collect();
        history.reverse();
        session.attempt = attempt.clone();
        session.state = Phase::Running;
        session.notice = None;
        session.history.push(Exchange {
            user: prompt.clone(),
            assistant: String::new(),
        });
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if existing.is_none() {
            insert_mission(&tx, &key, &id)?;
        }
        save(&tx, &key, &session)?;
        tx.commit()?;
        let task = match turn {
            Turn::Research if session.history.len() == 1 => "Use inspect_project to investigate actual source and docs. Explain your understanding and ask the user to confirm or correct it. Do not submit a proposal.",
            Turn::Research => "Resolve the user's feedback on your understanding. Discuss AGENTS.md, scripts, project documentation and required skills per phase. Do not submit a proposal yet.",
            Turn::Discuss => "Continue discussing outstanding choices. Once aligned, use propose_onboarding_setup with the user-visible summary and exact edits. Then ask for explicit confirmation.",
            Turn::Ready => "Sakti already applied the exact confirmed edits to its onboarding worktree. Make no further changes. Call onboarding_ready with an empty object and tell the user to review Changes and select Complete.",
        };
        let instructions = format!(
            "{}\n\n{task}\n\nAvailable workflow skills and suggested starting points:\n{skills}",
            prompts::with_common(prompts::ONBOARDING)
        );
        let request = RunRequest {
            attempt_id: attempt.clone(),
            selection: selection.ok_or(Error::Runtime)?,
            data_dir: (*root).clone(),
            cwd,
            purpose: RunPurpose::Onboarding,
            instructions,
            history,
            prompt,
        };
        Ok((id,Next::Run(Box::new(request), pinned, turn)))
    }).await?;
    let (mission_id, request) = request;
    match request {
        Next::Prepared => Ok((
            StatusCode::OK,
            Json(json!({"status":"prepared","mission_id":mission_id})),
        )),
        Next::Complete => Ok((
            StatusCode::OK,
            Json(json!({"status":"complete","mission_id":mission_id})),
        )),
        Next::Run(request, checkout, turn) => {
            tokio::spawn(run(
                service,
                project,
                mission_id.clone(),
                *request,
                checkout,
                turn,
            ));
            Ok((
                StatusCode::ACCEPTED,
                Json(json!({"status":"running","mission_id":mission_id})),
            ))
        }
    }
}

fn worktree_path(root: &std::path::Path, mission: &str, review: &Review) -> PathBuf {
    root.join("onboarding-worktrees")
        .join(format!("{mission}-{}", review.id))
}

impl Review {
    fn validate_skills(&self, conn: &Connection, root: &std::path::Path) -> Result<()> {
        if let Some(names) = &self.proposal.workflow
            && workflow_skills::select(conn, root, names).as_ref() != self.workflow.as_ref()
        {
            return Err(Error::Conflict);
        }
        Ok(())
    }
}

async fn run(
    service: Service,
    key: String,
    mission: String,
    mut request: RunRequest,
    pinned: GitCheckout,
    turn: Turn,
) {
    use crate::harnesses::toolkits::{self, RepositoryInspection, Submission};
    let cwd = request.cwd.clone();
    let attempt = request.attempt_id.clone();
    let (send, receive) = mpsc::channel(16);
    let staged = toolkits::Submitted::default();
    let ready = turn == Turn::Ready;
    if !ready {
        let repo = pinned.clone();
        let evidence = tokio::task::spawn_blocking(move || git::research_context(&repo))
            .await
            .unwrap_or_default();
        request.instructions.push_str("\n\nPinned Project evidence (JSON, read from Git by Sakti). Cite these paths or paths returned by inspect_project. Do not claim to have inspected a file without a real result. Do not invent files or use your own checkout.\n");
        request.instructions.push_str(&evidence);
    }
    let port = toolkits::onboarding_submission(
        &service.harnesses,
        &request,
        Submission {
            name: if ready {
                "onboarding_ready"
            } else {
                "propose_onboarding_setup"
            },
            description: if ready {
                "Record that confirmed setup is ready for the user to review and complete."
            } else {
                "Present a setup proposal for explicit user confirmation. Include exact reviewed file contents, using null to delete a file. Choose managed skill names by role in Captain, Specify, Build, Verify order, or omit workflow to keep existing choices."
            },
            schema: if ready {
                json!({"type":"object","additionalProperties":false,"properties":{}})
            } else {
                json!({
                    "type":"object","additionalProperties":false,"required":["summary","edits"],
                    "properties":{
                        "summary":{"type":"string","maxLength":8192},
                        "edits":{"type":"array","maxItems":16,"items":{
                            "type":"object","additionalProperties":false,"required":["path","content"],
                            "properties":{"path":{"type":"string","maxLength":512},"content":{"type":["string","null"],"maxLength":24576}}
                        }},
                        "workflow":{"type":"array","minItems":4,"maxItems":4,"items":{"type":"array","maxItems":4,"items":{"type":"string","maxLength":80}}}
                    }
                })
            },
            validate: Arc::new(move |args| {
                if ready {
                    args.as_object().is_some_and(|object| object.is_empty())
                } else {
                    serde_json::from_value::<Proposal>(args.clone())
                        .is_ok_and(|proposal| proposal.valid())
                }
            }),
            result: staged.clone(),
            human_approval: !ready,
        },
        RepositoryInspection {
            checkout: pinned,
            read: git::inspect,
            allow_submission: turn != Turn::Research,
        },
    );
    let future = port(request, send, service.stop);
    let collect = collect_reply(receive, &service.root, &key, &attempt);
    let (result, (text, overflow)) = tokio::join!(future, collect);
    let reply = result
        .map_err(|error| {
            tracing::warn!(event = "onboarding_runtime_failed", %attempt, code = ?error.code);
            "The onboarding runtime failed. Check the selected runtime and retry."
        })
        .and_then(|_| {
            if overflow {
                return Err("The onboarding reply was too long. Ask for a shorter response.");
            }
            Ok(staged.get().cloned())
        });
    let saved = blocking({
        let attempt = attempt.clone();
        move || {
            let conn = db::open(service.root.join("host.sqlite3"), db::Policy::Delivery)?;
            let mut session = load(&conn, &key)?.ok_or(Error::Conflict)?;
            if session.attempt != attempt || session.state != Phase::Running {
                return Err(Error::Conflict);
            }
            if let Some(last) = session.history.last_mut() {
                last.assistant = text;
            }
            match reply {
                Ok(submitted) => {
                    session.state = Phase::Discussing;
                    if ready {
                        let result = submitted.ok_or(Error::Conflict).and_then(|_| {
                            let review = session.review.as_mut().filter(|review| review.confirmed).ok_or(Error::Conflict)?;
                            let repo = checkout(&conn, &key)?;
                            let tree = git::identify(&repo, &worktree_path(&service.root, &mission, review))?;
                            review.diff = Some(git::reviewed(&tree, &session.baseline, &review.proposal.edits)?);
                            Ok(())
                        });
                        if result.is_ok() {
                            session.state = Phase::Ready;
                        } else {
                            session.state = Phase::Failed;
                            session.notice = Some("The confirmed setup is not ready. Check the worktree or retry the readiness step.".into());
                        }
                    } else if let Some(proposal) = submitted.and_then(|value| serde_json::from_value::<Proposal>(value).ok()) {
                        let workflow = match &proposal.workflow {
                            None => Some(None),
                            Some(selection) => workflow_skills::select(&conn, &service.root, selection).map(Some),
                        };
                        if let Some(workflow) = workflow {
                            session.review = Some(Review {
                                id: attempt.clone(),
                                proposal,
                                confirmed: false,
                                diff: None,
                                workflow,
                            });
                        } else {
                            session.notice = Some("The proposal includes an unavailable skill. Ask the agent to revise the choices.".into());
                        }
                    }
                }
                Err(notice) => {
                    session.state = Phase::Failed;
                    session.notice = Some(notice.into());
                }
            }
            save(&conn, &key, &session)?;
            Ok(())
        }
    })
    .await;
    let _ = fs::remove_dir(cwd);
    if saved.is_err() {
        tracing::error!(event = "onboarding_save_failed", %attempt);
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
