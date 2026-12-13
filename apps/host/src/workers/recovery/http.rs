use super::store::{self, ReadError};
use crate::db;
use axum::{
    Json, Router,
    extract::{Path, RawQuery, State, rejection::PathRejection},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use serde::Serialize;
use serde_json::json;
use std::path::PathBuf;

pub(crate) fn router(data_root: PathBuf) -> Router {
    Router::new()
        .route(
            "/v1/missions/{id}/work-slices/{slice}/attempts/{attempt}/recovery",
            get(recovery).head(method).fallback(method),
        )
        .with_state(data_root)
}

fn response(status: StatusCode, value: impl Serialize) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

async fn method() -> Response {
    response(
        StatusCode::METHOD_NOT_ALLOWED,
        json!({"code":"method_not_allowed"}),
    )
}

impl IntoResponse for ReadError {
    fn into_response(self) -> Response {
        let (status, code) = match self {
            Self::Invalid => (StatusCode::BAD_REQUEST, "invalid_request"),
            Self::Mission => (StatusCode::NOT_FOUND, "mission_not_found"),
            Self::Slice => (StatusCode::NOT_FOUND, "work_slice_not_found"),
            Self::Attempt => (StatusCode::NOT_FOUND, "attempt_not_found"),
            Self::Store => (StatusCode::SERVICE_UNAVAILABLE, "store_unavailable"),
        };
        response(status, json!({"code":code}))
    }
}

type Scope = Result<Path<(String, String, String)>, PathRejection>;

async fn recovery(
    State(root): State<PathBuf>,
    path: Scope,
    RawQuery(query): RawQuery,
) -> Result<Response, ReadError> {
    let Path((mid, sid, aid)) = path.map_err(|_| ReadError::Invalid)?;
    if query.is_some()
        || !store::canonical(&mid)
        || !store::canonical(&aid)
        || !(1..=64).contains(&sid.len())
        || !sid
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    {
        return Err(ReadError::Invalid);
    }
    let value = tokio::task::spawn_blocking(move || {
        let file = root.join("host.sqlite3");
        if !file.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return Err(ReadError::Store);
        }
        let mut db = db::open(file, db::Policy::Observation)?;
        let tx = db.transaction()?;
        let result = store::read(&tx, &mid, &sid, aid)?;
        tx.commit()?;
        Ok(result)
    })
    .await
    .map_err(|_| ReadError::Store)??;
    Ok(response(StatusCode::OK, value))
}
