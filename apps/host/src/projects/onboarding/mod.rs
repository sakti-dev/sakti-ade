//! Project-scoped setup conversation and human approval. The agent drafts
//! configuration from bounded evidence; only the completion action writes Git.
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
use std::{fs, path::PathBuf, sync::Arc};
use tokio::sync::{mpsc, watch};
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
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Files {
    agents_md: Option<String>,
    config: Option<crate::projects::settings::Settings>,
}
impl Files {
    fn entries(&self) -> Vec<(&'static str, String)> {
        let mut files = Vec::with_capacity(2);
        if let Some(text) = &self.agents_md {
            files.push((git::AGENTS, text.clone()));
        }
        if let Some(config) = &self.config {
            files.push((
                git::CONFIG,
                format!(
                    "{}\n",
                    serde_json::to_string_pretty(config).expect("typed setup config")
                ),
            ));
        }
        files
    }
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
    draft: Option<Files>,
    notice: Option<String>,
    #[serde(default)]
    workflow_round: Option<workflow_skills::Round>,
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
    Complete {
        attempt: String,
    },
}

enum Next {
    Prepared,
    Complete,
    Discuss,
    Run(Box<RunRequest>, bool, bool),
}

const INITIAL: &str = "Start the Project setup conversation. Review the attached Project evidence and ask me about any missing decision before staging a draft.";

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
    raw.as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(Into::into)
}

fn save(conn: &Connection, project: &str, session: &Session) -> Result<()> {
    conn.execute(
        "INSERT INTO project_onboarding VALUES (?1,?2) ON CONFLICT(project_id) DO UPDATE SET document=excluded.document",
        (project, serde_json::to_string(session)?),
    )?;
    Ok(())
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
                fields.remove("workflow_round");
                fields.remove("workflow");
            }
            visible["workflow_summary"] = json!(session.workflow.as_ref().map(|w| w.notes()));
            return Ok(Json(json!({"mission_id":mission_id,"session":visible})));
        }
        let repo = checkout(&conn, &project)?;
        let (agents, config, _) = git::evidence(&repo.root)?;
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
    let root = service.root.clone();
    let key = project.clone();
    let request = blocking(move || {
        let mut conn = db::open(root.join("host.sqlite3"), db::Policy::Delivery)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let repo = checkout(&tx, &key)?;
        let saved = load(&tx, &key)?;
        let current_branch = git::branch(&repo)?;
        let (agents, config, evidence) = git::evidence(&repo.root)?;
        if matches!(action, Action::Prepare | Action::Start { .. }) {
            tx.execute(
                "INSERT INTO onboarding_missions(mission_id,project_id) VALUES(?,?)
                 ON CONFLICT(project_id) DO NOTHING",
                (Uuid::new_v4().to_string(), &key),
            )?;
        }
        let id = mission_id(&tx,&key)?.ok_or(Error::Unknown)?;
        let (mut session, prompt) = match action {
            Action::Prepare => {
                tx.commit()?;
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
                let draft = session.draft.as_ref().ok_or(Error::Conflict)?;
                git::complete(&repo, &session.branch, draft)?;
                session.state = Phase::Done;
                save(&tx, &key, &session)?;
                tx.commit()?;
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
                let mut session = Session {
                    branch: current_branch,
                    attempt: String::new(),
                    state: Phase::Running,
                    history: Vec::new(),
                    draft: None,
                    notice: None,
                    workflow_round: None,
                    workflow: None,
                };
                if let Some((round, question)) = workflow_skills::round(&tx, &root) {
                    session.attempt = Uuid::new_v4().to_string();
                    session.state = Phase::Discussing;
                    session.workflow_round = Some(round);
                    session.history.push(Exchange {
                        user: "Set up this Project.".into(),
                        assistant: question,
                    });
                    save(&tx, &key, &session)?;
                    tx.commit()?;
                    return Ok((id,Next::Discuss));
                }
                (session, INITIAL.to_owned())
            }
            Action::Message { text } => {
                let mut session = saved.ok_or(Error::Conflict)?;
                if session.branch != current_branch || matches!(session.state, Phase::Running | Phase::Done) {
                    return Err(Error::Conflict);
                }
                if text.trim().is_empty() || text.len() > 8192 || session.history.len() >= 16 {
                    return Err(Error::Invalid);
                }
                if let Some(ref round) = session.workflow_round {
                    let Some(workflow) = round.parse(&text) else {
                        session.notice = Some("Answer Q1 through Q4 with yes, none, or listed skill names. You can also reply skip.".into());
                        save(&tx, &key, &session)?;
                        tx.commit()?;
                        return Ok((id,Next::Discuss));
                    };
                    session.workflow = Some(workflow);
                    session.workflow_round = None;
                }
                (session, text)
            }
        };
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
        save(&tx, &key, &session)?;
        tx.commit()?;
        let instructions = format!(
            "{}\n\nAGENTS.md exists: {agents}. Configuration exists: {config}.\nEvidence: {evidence}",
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
        Ok((id,Next::Run(Box::new(request), agents, config)))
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
        Next::Discuss => Ok((
            StatusCode::ACCEPTED,
            Json(json!({"status":"discussing","mission_id":mission_id})),
        )),
        Next::Run(request, agents, config) => {
            let attempt = request.attempt_id.clone();
            tokio::spawn(run(service, project, *request, agents, config, attempt));
            Ok((
                StatusCode::ACCEPTED,
                Json(json!({"status":"running","mission_id":mission_id})),
            ))
        }
    }
}

async fn run(
    service: Service,
    key: String,
    request: RunRequest,
    agents: bool,
    config: bool,
    attempt: String,
) {
    let cwd = request.cwd.clone();
    let (send, mut receive) = mpsc::channel(16);
    let staged = crate::harnesses::toolkits::Submitted::default();
    let required: Vec<_> = [(agents, "agents_md"), (config, "config")]
        .into_iter()
        .filter_map(|(exists, name)| (!exists).then_some(name))
        .collect();
    let port = crate::harnesses::toolkits::submission(
        &service.harnesses,
        &request,
        crate::harnesses::toolkits::Submission {
            name: "propose_onboarding_draft",
            description: "Stage missing Project setup files for human review. The Complete action applies reviewed files.",
            schema: json!({
                "type":"object","additionalProperties":false,"required":required,
                "properties":{
                    "agents_md":{"type":"string","maxLength":32768},
                    "config":{"type":"object","additionalProperties":false,"required":["scripts"],
                        "properties":{"scripts":{"type":"array","items":{"type":"object","additionalProperties":false,
                            "required":["name","command","mode","cwd"],"properties":{
                                "name":{"type":"string"},"command":{"type":"string"},
                                "mode":{"enum":["task","service"]},"cwd":{"type":"string"}
                            }}}}}
                }
            }),
            validate: Arc::new(move |args| {
                serde_json::from_value::<Files>(args.clone()).is_ok_and(|draft| {
                    (!agents
                        || !args
                            .as_object()
                            .is_some_and(|o| o.contains_key("agents_md")))
                        && (!config || !args.as_object().is_some_and(|o| o.contains_key("config")))
                        && (agents
                            || draft
                                .agents_md
                                .as_ref()
                                .is_some_and(|md| !md.trim().is_empty()))
                        && (config
                            || draft
                                .config
                                .as_ref()
                                .is_some_and(crate::projects::settings::Settings::valid))
                })
            }),
            result: staged.clone(),
            human_approval: true,
        },
    );
    let future = port(request, send, service.stop);
    let collect = async {
        let mut text = String::new();
        while let Some(RunEvent::TextDelta(delta)) = receive.recv().await {
            if text.len() <= 32 * 1024 {
                text.push_str(&delta);
            }
        }
        text
    };
    let (result, text) = tokio::join!(future, collect);
    let reply = result
        .map_err(|error| {
            tracing::warn!(event = "onboarding_runtime_failed", %attempt, code = ?error.code);
            "The onboarding runtime failed. Check the selected runtime and send a message to retry."
        })
        .and_then(|_| {
            if text.len() > 32 * 1024 {
                return Err("The onboarding reply was too long. Ask for a shorter response.");
            }
            Ok(staged
                .get()
                .and_then(|args| serde_json::from_value::<Files>(args.clone()).ok()))
        });
    let saved = blocking({
        let attempt = attempt.clone();
        move || {
            let conn = db::open(service.root.join("host.sqlite3"), db::Policy::Delivery)?;
            let mut session = load(&conn, &key)?.ok_or(Error::Conflict)?;
            if session.attempt != attempt || session.state != Phase::Running {
                return Err(Error::Conflict);
            }
            match reply {
                Ok(mut draft) => {
                    if let Some(notes) = session.workflow.as_ref().map(|w| w.notes())
                        && !notes.is_empty()
                        && let Some(md) = draft.as_mut().and_then(|draft| draft.agents_md.as_mut())
                    {
                        md.push_str("\n\n## Workflow Skills\n\n");
                        md.push_str(&notes);
                    }
                    if let Some(last) = session.history.last_mut() {
                        last.assistant = text;
                    }
                    if let Some(draft) = draft {
                        session.draft = Some(draft);
                    }
                    session.state = if session.draft.is_some() {
                        Phase::Ready
                    } else {
                        Phase::Discussing
                    };
                }
                Err(notice) => {
                    if let Some(last) = session.history.last_mut() {
                        last.assistant = text;
                    }
                    session.state = Phase::Failed;
                    session.notice = Some(notice.into());
                }
            }
            save(&conn, &key, &session)?;
            let _ = fs::remove_dir(cwd);
            Ok(())
        }
    })
    .await;
    if saved.is_err() {
        tracing::error!(event = "onboarding_save_failed", %attempt);
    }
}
