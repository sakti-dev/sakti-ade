use super::{Error, Result, canonical, store};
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
            "/v1/missions/{id}/worker-blockers",
            get(blockers).head(method).fallback(method),
        )
        .route(
            "/v1/missions/{id}/work-slices/{slice}/attempts",
            get(history).head(method).fallback(method),
        )
        .route(
            "/v1/missions/{id}/work-slices/{slice}/attempts/{attempt}",
            get(detail).head(method).fallback(method),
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

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, code) = match self {
            Self::Invalid => (StatusCode::BAD_REQUEST, "invalid_request"),
            Self::MissingMission => (StatusCode::NOT_FOUND, "mission_not_found"),
            Self::MissingSlice => (StatusCode::NOT_FOUND, "work_slice_not_found"),
            Self::MissingAttempt => (StatusCode::NOT_FOUND, "attempt_not_found"),
            Self::Store => (StatusCode::SERVICE_UNAVAILABLE, "store_unavailable"),
        };
        response(status, json!({"code":code}))
    }
}

type Route<T> = std::result::Result<Path<T>, PathRejection>;

fn slice_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn page(query: Option<String>) -> Result<(Option<String>, usize)> {
    let (mut cursor, mut limit) = (None, None);
    if let Some(raw) = query {
        for field in raw.split('&') {
            match field.split_once('=') {
                Some(("cursor", id)) if cursor.is_none() && canonical(id) => {
                    cursor = Some(id.to_owned());
                }
                Some(("limit", n)) if limit.is_none() && n.bytes().all(|b| b.is_ascii_digit()) => {
                    limit = Some(
                        n.parse::<usize>()
                            .ok()
                            .filter(|value| (1..=100).contains(value))
                            .ok_or(Error::Invalid)?,
                    );
                }
                _ => return Err(Error::Invalid),
            }
        }
    }
    Ok((cursor, limit.unwrap_or(25)))
}

async fn blockers(
    State(root): State<PathBuf>,
    path: Route<String>,
    RawQuery(query): RawQuery,
) -> Result<Response> {
    let Path(mid) = path.map_err(|_| Error::Invalid)?;
    if !canonical(&mid) || query.is_some() {
        return Err(Error::Invalid);
    }
    let value = store::read(root, async move |db| store::blockers(db, mid).await).await?;
    Ok(response(StatusCode::OK, value))
}

async fn history(
    State(root): State<PathBuf>,
    path: Route<(String, String)>,
    RawQuery(query): RawQuery,
) -> Result<Response> {
    let Path((mid, sid)) = path.map_err(|_| Error::Invalid)?;
    if !canonical(&mid) || !slice_id(&sid) {
        return Err(Error::Invalid);
    }
    let (cursor, limit) = page(query)?;
    let value = store::read(root, async move |db| {
        store::history(db, mid, sid, cursor.as_deref(), limit).await
    })
    .await?;
    Ok(response(StatusCode::OK, value))
}

async fn detail(
    State(root): State<PathBuf>,
    path: Route<(String, String, String)>,
    RawQuery(query): RawQuery,
) -> Result<Response> {
    let Path((mid, sid, aid)) = path.map_err(|_| Error::Invalid)?;
    if !canonical(&mid) || !slice_id(&sid) || !canonical(&aid) || query.is_some() {
        return Err(Error::Invalid);
    }
    let value = store::read(root, async move |db| {
        store::detail(db, mid, sid, &aid).await
    })
    .await?;
    Ok(response(StatusCode::OK, value))
}
