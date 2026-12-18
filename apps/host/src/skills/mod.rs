mod catalog;
mod installer;
mod local;
mod store;
#[cfg(test)]
mod tests;

use std::{path::PathBuf, sync::Arc};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State, rejection::JsonRejection},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, put},
};
use sakti_protocol::{InstallSkill, MANAGED_SKILLS_PATH, ManagedSkills, SetSkillEnabled};
use tokio::sync::Mutex;

#[derive(Clone)]
struct Skills {
    root: PathBuf,
    install: Arc<Mutex<()>>,
}

#[derive(Clone, Copy, Debug)]
enum Error {
    InvalidRequest,
    Busy,
    NotFound,
    Ambiguous,
    UnsafeFiles,
    Download,
    Unavailable,
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, code) = match self {
            Self::InvalidRequest => (StatusCode::BAD_REQUEST, "invalid_request"),
            Self::Busy => (StatusCode::CONFLICT, "skill_install_busy"),
            Self::NotFound => (StatusCode::NOT_FOUND, "skill_not_found"),
            Self::Ambiguous => (StatusCode::CONFLICT, "skill_ambiguous"),
            Self::UnsafeFiles => (StatusCode::UNPROCESSABLE_ENTITY, "skill_files_invalid"),
            Self::Download => (StatusCode::BAD_GATEWAY, "skill_download_failed"),
            Self::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "store_unavailable"),
        };
        reply(status, serde_json::json!({"code": code}))
    }
}

pub(crate) fn router(root: PathBuf) -> Router {
    let local = local::router(root.clone());
    Router::new()
        .route(MANAGED_SKILLS_PATH, get(list).post(install))
        .route("/v1/skills/managed/{id}", put(set_enabled))
        .layer(DefaultBodyLimit::max(4096))
        .with_state(Skills {
            root,
            install: Arc::new(Mutex::new(())),
        })
        .merge(catalog::router())
        .merge(local)
}

async fn list(State(state): State<Skills>) -> Result<Response, Error> {
    let skills = blocking(move || store::list(&state.root)).await?;
    Ok(reply(StatusCode::OK, ManagedSkills { skills }))
}

async fn install(
    State(state): State<Skills>,
    body: Result<Json<InstallSkill>, JsonRejection>,
) -> Result<Response, Error> {
    let Json(request) = body.map_err(|_| Error::InvalidRequest)?;
    let key = installer::SkillKey::parse(&request)?;
    let permit = state.install.try_lock_owned().map_err(|_| Error::Busy)?;
    let root = state.root.clone();
    let lookup = key.clone();
    if let Some(existing) = blocking(move || store::find(&root, &lookup)).await? {
        return Ok(reply(StatusCode::OK, existing));
    }
    let root = state.root.clone();
    let stage = blocking(move || installer::staging(&root)).await?;
    let checkout = installer::checkout(&stage, &key).await?;
    let (files, name) = installer::copy_selected(&stage, &checkout, &key).await?;
    let installed = blocking(move || {
        // Keep the permit and staging files alive through publication even if
        // the HTTP client disconnects while SQLite is committing the record.
        let _install = permit;
        let _stage = stage;
        store::publish(&state.root, key, name, &files)
    })
    .await?;
    Ok(reply(StatusCode::CREATED, installed))
}

async fn set_enabled(
    State(state): State<Skills>,
    Path(id): Path<String>,
    body: Result<Json<SetSkillEnabled>, JsonRejection>,
) -> Result<Response, Error> {
    let id = uuid::Uuid::parse_str(&id).map_err(|_| Error::InvalidRequest)?;
    let Json(request) = body.map_err(|_| Error::InvalidRequest)?;
    let skill = blocking(move || store::set_enabled(&state.root, id, request.enabled)).await?;
    Ok(reply(StatusCode::OK, skill))
}

async fn blocking<T: Send + 'static>(
    run: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    tokio::task::spawn_blocking(run)
        .await
        .map_err(|_| Error::Unavailable)?
}

fn reply(status: StatusCode, body: impl serde::Serialize) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}
