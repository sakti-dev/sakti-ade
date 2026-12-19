use crate::db;
use axum::{
    Json, Router,
    extract::{
        Path, Query, State,
        rejection::{PathRejection, QueryRejection},
    },
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use serde::Deserialize;
use std::path::PathBuf;

pub(crate) fn router(root: PathBuf) -> Router {
    Router::new()
        .route(
            &format!(
                "{}/{{artifact_id}}",
                sakti_protocol::CODEMODE_ARTIFACTS_PATH
            ),
            get(slice),
        )
        .with_state(root)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    offset: Option<u64>,
    limit: Option<u64>,
}

async fn slice(
    State(root): State<PathBuf>,
    id: Result<Path<String>, PathRejection>,
    page: Result<Query<Page>, QueryRejection>,
) -> Response {
    let headers = [(header::CACHE_CONTROL, "no-store")];
    let Ok(Path(id)) = id else {
        return (StatusCode::BAD_REQUEST, headers).into_response();
    };
    let Ok(Query(page)) = page else {
        return (StatusCode::BAD_REQUEST, headers).into_response();
    };
    if !(1..=128).contains(&id.len())
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return (StatusCode::BAD_REQUEST, headers).into_response();
    }
    let result = tokio::task::spawn_blocking(move || {
        let c = db::open(root.join("host.sqlite3"), db::Policy::Observation).ok()?;
        db::codemode::read_overflow_slice(
            &c,
            &root,
            &id,
            page.offset.unwrap_or(0),
            page.limit.unwrap_or(40_960),
        )
        .ok()
    })
    .await;
    match result {
        Ok(Some(Some(body))) => (headers, Json(body)).into_response(),
        Ok(Some(None)) => (StatusCode::NOT_FOUND, headers).into_response(),
        _ => (StatusCode::INTERNAL_SERVER_ERROR, headers).into_response(),
    }
}
