//! One owner for managed script processes, independent of terminal visibility.
mod discovery;
mod process;

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, LazyLock, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
};

use axum::{
    Json, Router,
    extract::{Path as Route, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Grant, Role,
    codemode::{
        roles::CodemodeRole,
        supervisor::{COMMAND_SCOPE, CommandScope},
    },
};

type Result<T> = std::result::Result<T, Error>;
const MAX_SESSIONS: usize = 128;
type RunKey = (String, String);
enum Scope {
    Mission(String),
    Project(String),
}
static HOSTS: LazyLock<Mutex<BTreeMap<PathBuf, Weak<Scripts>>>> = LazyLock::new(Mutex::default);

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum Error {
    Invalid,
    Unknown,
    Unauthorized,
    Unavailable,
    Launch,
    Cleanup,
}
impl From<rusqlite::Error> for Error {
    fn from(_: rusqlite::Error) -> Self {
        Self::Unavailable
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let status = match self {
            Self::Invalid => StatusCode::BAD_REQUEST,
            Self::Unknown => StatusCode::NOT_FOUND,
            Self::Unauthorized => StatusCode::FORBIDDEN,
            Self::Cleanup => StatusCode::CONFLICT,
            Self::Unavailable | Self::Launch => StatusCode::SERVICE_UNAVAILABLE,
        };
        (status, Json(json!({"error": self}))).into_response()
    }
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Action {
    Status,
    Run,
    Restart,
    Stop,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    action: Action,
    script_id: Option<String>,
}

pub(crate) struct Scripts {
    root: PathBuf,
    runs: tokio::sync::Mutex<BTreeMap<RunKey, process::Run>>,
    closing: AtomicBool,
}

impl Scripts {
    pub(crate) fn open(root: PathBuf) -> Arc<Self> {
        let mut hosts = HOSTS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = hosts.get(&root).and_then(Weak::upgrade) {
            return existing;
        }
        hosts.retain(|_, weak| weak.strong_count() > 0);
        let host = Arc::new(Self {
            root: root.clone(),
            runs: Default::default(),
            closing: AtomicBool::new(false),
        });
        hosts.insert(root, Arc::downgrade(&host));
        host
    }

    pub(crate) async fn shutdown(&self) -> std::result::Result<(), String> {
        self.closing.store(true, Ordering::Release);
        let runs = self.runs.lock().await;
        let mut failed = false;
        for run in runs.values() {
            run.request_stop();
        }
        for run in runs.values() {
            failed |= run.stopped().await.is_err();
        }
        if failed {
            Err("Could not reap a managed script".into())
        } else {
            Ok(())
        }
    }

    async fn execute(
        &self,
        scope: Scope,
        request: Request,
        worker: Option<String>,
        grant: Option<Arc<Grant>>,
        output: bool,
        command: Option<CommandScope>,
    ) -> Result<Value> {
        let selected = request.script_id.as_deref();
        if selected.is_some_and(|id| id.len() > 133)
            || (request.action != Action::Status && selected.is_none())
        {
            return Err(Error::Invalid);
        }
        let project = if let Some(s) = command
            .as_ref()
            .filter(|s| s.policy.role == CodemodeRole::BuildWorker)
        {
            let [project] = s.policy.projects.as_slice() else {
                return Err(Error::Unauthorized);
            };
            Some(project.project_id.clone())
        } else if let Some(attempt) = worker.filter(|_| request.action != Action::Status) {
            let root = self.root.clone();
            Some(
                tokio::task::spawn_blocking(move || -> Result<String> {
                    let db =
                        crate::db::open(root.join("host.sqlite3"), crate::db::Policy::Observation)?;
                    Ok(db.query_row(
                        "SELECT project_id FROM lifecycle_worker_attempts WHERE attempt_id=?",
                        [&attempt],
                        |row| row.get(0),
                    )?)
                })
                .await
                .map_err(|_| Error::Unavailable)??,
            )
        } else {
            None
        };
        if let (Some(project), Some(selected)) = (&project, selected)
            && !selected
                .split_once(':')
                .is_some_and(|(id, _)| id == project)
        {
            return Err(Error::Unauthorized);
        }
        let root = self.root.clone();
        let owner = match &scope {
            Scope::Mission(id) => id.clone(),
            Scope::Project(id) => format!("project:{id}"),
        };
        // Code Mode may not stop, restart or reuse an unconfined UI/legacy process.
        let owner = command.as_ref().map_or(owner.clone(), |ctx| {
            format!(
                "codemode:{}:{}:{}",
                owner,
                ctx.scope.key(),
                ctx.conversation
            )
        });
        let filter = project.clone();
        let mut projects = tokio::task::spawn_blocking(move || match scope {
            Scope::Mission(id) => discovery::catalog(&root, &id, filter.as_deref()),
            Scope::Project(id) => discovery::project_catalog(&root, &id),
        })
        .await
        .map_err(|_| Error::Unavailable)??;
        if let Some(ctx) = &command {
            projects.retain(|p| ctx.policy.projects.iter().any(|m| m.project_id == p.id));
        }
        let mut runs = self.runs.lock().await;
        if command.as_ref().is_some_and(|ctx| *ctx.stop.borrow()) {
            return Err(Error::Unauthorized);
        }
        if self.closing.load(Ordering::Acquire) {
            return Err(Error::Unavailable);
        }
        if let Some(grant) = grant.as_ref()
            && !grant.active().await
        {
            return Err(Error::Unauthorized);
        }
        if request.action == Action::Status {
            let matching = |id: &str| selected.is_none_or(|selected| id == selected);
            let mut projects = projects;
            for project in &mut projects {
                project.scripts.retain(|script| matching(&script.id));
                if selected.is_some() {
                    project.splits.clear();
                }
            }
            let runs: Vec<_> = runs
                .iter()
                .filter(|((scope, id), _)| {
                    scope == &owner
                        && matching(id)
                        && project.as_ref().is_none_or(|project| {
                            id.split_once(':').is_some_and(|(id, _)| id == project)
                        })
                })
                .map(|(_, run)| run.snapshot(output))
                .collect();
            if selected.is_some()
                && runs.is_empty()
                && !projects.iter().any(|p| !p.scripts.is_empty())
            {
                return Err(Error::Unknown);
            }
            let mut value = json!({"projects":projects, "runs":runs});
            if let Some(projects) = value["projects"].as_array_mut() {
                for project in projects {
                    if let Some(scripts) = project["scripts"].as_array_mut() {
                        for script in scripts {
                            let result = script["id"]
                                .as_str()
                                .and_then(|id| runs.iter().find(|run| run.script_id == id));
                            script["state"] = result
                                .map_or_else(|| json!("idle"), |run| json!(run.outcome.state));
                            script["exit_code"] =
                                json!(result.and_then(|run| run.outcome.exit_code));
                        }
                    }
                }
            }
            return Ok(value);
        }
        let selected = selected.ok_or(Error::Invalid)?;
        let key = (owner, selected.to_owned());
        if request.action == Action::Stop {
            let run = runs.get(&key).ok_or(Error::Unknown)?;
            run.request_stop();
            run.stopped().await?;
            return Ok(json!({"run":run.snapshot(false)}));
        }
        if let Some(run) = runs.get(&key)
            && run.occupied()
            && request.action == Action::Run
        {
            return Ok(json!({"run":run.snapshot(false)}));
        }
        let (project, script) = projects
            .iter()
            .find_map(|p| {
                p.scripts
                    .iter()
                    .find(|script| script.id == selected)
                    .map(|script| (p, script))
            })
            .ok_or(Error::Unknown)?;
        let cwd = project.directory.as_deref().ok_or(Error::Unavailable)?;
        if let Some(run) = runs.get(&key) {
            run.request_stop();
            run.stopped().await?;
        } else if runs.len() >= MAX_SESSIONS {
            return Err(Error::Unavailable);
        }
        if let Some(grant) = grant.as_ref()
            && !grant.active().await
        {
            return Err(Error::Unauthorized);
        }
        let run = if let Some(ctx) = command {
            if *ctx.stop.borrow() {
                return Err(Error::Unauthorized);
            }
            let mount = ctx
                .policy
                .project(Some(&project.id))
                .map_err(|_| Error::Unauthorized)?;
            let sub = script
                .cwd
                .as_ref()
                .map_or(Ok(std::path::Path::new("")), |d| d.strip_prefix(cwd))
                .map_err(|_| Error::Unauthorized)?;
            let sub = super::workspace::paths::relative(sub).map_err(|_| Error::Unauthorized)?;
            let authorized = mount.worktree_root.clone();
            let cwd = authorized.join(sub);
            let manager = project.manager;
            let script = script.clone();
            let root = self.root.clone();
            tokio::task::spawn_blocking(move || {
                if *ctx.stop.borrow() {
                    return Err(Error::Unauthorized);
                }
                process::Run::launch_scoped(&root, &authorized, &cwd, manager, script, ctx.stop)
            })
            .await
            .map_err(|_| Error::Launch)??
        } else {
            process::Run::launch(&self.root, cwd, project.manager, script.clone())?
        };
        let snapshot = run.snapshot(false);
        runs.insert(key, run);
        Ok(json!({"run":snapshot}))
    }

    async fn submit(
        self: Arc<Self>,
        scope: Scope,
        request: Request,
        worker: Option<String>,
        grant: Option<Arc<Grant>>,
        output: bool,
    ) -> Result<Value> {
        // A disconnected Client must not cancel a restart between stop and start.
        tokio::spawn(async move {
            self.execute(scope, request, worker, grant, output, None)
                .await
        })
        .await
        .map_err(|_| Error::Unavailable)?
    }
}

pub(crate) fn router(scripts: Arc<Scripts>) -> Router {
    Router::new()
        .route("/v1/missions/{id}/scripts", get(status).post(action))
        .route(
            "/v1/projects/{id}/scripts",
            get(project_status).post(project_action),
        )
        .with_state(scripts)
}

async fn status(State(scripts): State<Arc<Scripts>>, Route(id): Route<String>) -> Result<Response> {
    status_for(scripts, Scope::Mission(id)).await
}

async fn project_status(
    State(scripts): State<Arc<Scripts>>,
    Route(id): Route<String>,
) -> Result<Response> {
    status_for(scripts, Scope::Project(id)).await
}

async fn status_for(scripts: Arc<Scripts>, scope: Scope) -> Result<Response> {
    let result = scripts
        .submit(
            scope,
            Request {
                action: Action::Status,
                script_id: None,
            },
            None,
            None,
            true,
        )
        .await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(result)).into_response())
}

async fn action(
    State(scripts): State<Arc<Scripts>>,
    Route(id): Route<String>,
    Json(request): Json<Request>,
) -> Result<Json<Value>> {
    scripts
        .submit(Scope::Mission(id), request, None, None, false)
        .await
        .map(Json)
}

async fn project_action(
    State(scripts): State<Arc<Scripts>>,
    Route(id): Route<String>,
    Json(request): Json<Request>,
) -> Result<Json<Value>> {
    scripts
        .submit(Scope::Project(id), request, None, None, false)
        .await
        .map(Json)
}

pub(super) async fn invoke(grant: Arc<Grant>, args: &Value) -> Option<Value> {
    let request = serde_json::from_value(args.clone()).ok()?;
    let (mission, worker) = match &grant.role {
        Role::Build { mission, .. } => (mission.clone(), None),
        Role::Worker {
            mission, attempt, ..
        } => (mission.clone(), Some(attempt.clone())),
        _ => return None,
    };
    let scripts = HOSTS.lock().ok()?.get(&grant.root)?.upgrade()?;
    Some(
        match scripts
            .submit(Scope::Mission(mission), request, worker, Some(grant), false)
            .await
        {
            Ok(result) => result,
            Err(error) => json!({"error":error}),
        },
    )
}

/// No legacy Grant or caller-provided checkout. The Supervisor supplies the
/// immutable project mounts and live cancellation fence for this admission.
pub(crate) async fn invoke_codemode(
    root: PathBuf,
    mission_id: &str,
    args: &Value,
) -> std::result::Result<Value, String> {
    let scope = COMMAND_SCOPE
        .try_with(Clone::clone)
        .map_err(|_| "missing supervised script context")?;
    if root != scope.policy.host_data_dir
        || !matches!(
            scope.policy.role,
            CodemodeRole::BuildWorker | CodemodeRole::LeaderBuild
        )
        || *scope.stop.borrow()
    {
        return Err("script grant unavailable".into());
    }
    let request = serde_json::from_value(args.clone()).map_err(|_| "invalid script request")?;
    Scripts::open(root)
        .execute(
            Scope::Mission(mission_id.to_owned()),
            request,
            None,
            None,
            false,
            Some(scope),
        )
        .await
        .map_err(|e| format!("configured script unavailable: {e:?}"))
}
