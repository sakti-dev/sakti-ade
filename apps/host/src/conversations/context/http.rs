//! Read-only evidence for the Context inspector. Existing chat endpoints own
//! session navigation and transcript order. An operation is one runtime turn.
use std::path::PathBuf;

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::store::{read_context, read_raw, read_worker_operations};

pub(crate) fn router(root: PathBuf) -> Router {
    Router::new()
        .route("/v1/conversation-context/{operation}", get(context))
        .route("/v1/conversation-context/{operation}/raw", get(raw_context))
        .route(
            "/v1/conversation-context/workers/{attempt}",
            get(worker_operations),
        )
        .with_state(root)
}

#[derive(Default, Deserialize)]
struct Page {
    after_tool: Option<i64>,
}

type ContextError = (StatusCode, Json<Value>);

fn error(status: StatusCode, code: &'static str) -> ContextError {
    (status, Json(json!({"code": code})))
}

async fn context(
    State(root): State<PathBuf>,
    Path(operation): Path<String>,
    Query(page): Query<Page>,
) -> Result<Response, ContextError> {
    let operation = Uuid::parse_str(&operation)
        .map_err(|_| error(StatusCode::BAD_REQUEST, "invalid_operation_id"))?
        .to_string();
    if page.after_tool.is_some_and(|after| after < 0) {
        return Err(error(StatusCode::BAD_REQUEST, "invalid_tool_cursor"));
    }
    let value = read_context(&root, &operation, page.after_tool.unwrap_or_default())
        .await
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "context_unavailable"))?
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "unknown_operation"))?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(value)).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCursor {
    after: Option<u64>,
}

async fn raw_context(
    State(root): State<PathBuf>,
    Path(op): Path<String>,
    page: Result<Query<RawCursor>, axum::extract::rejection::QueryRejection>,
) -> Response {
    let respond = |status: StatusCode, body: Value| {
        (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
    };
    let Ok(id) = Uuid::parse_str(&op) else {
        return respond(
            StatusCode::BAD_REQUEST,
            json!({"code":"invalid_operation_id"}),
        );
    };
    let Ok(Query(cursor)) = page else {
        return respond(
            StatusCode::BAD_REQUEST,
            json!({"code":"invalid_raw_cursor"}),
        );
    };
    let after = cursor.after.unwrap_or_default();
    if after > 9_007_199_254_740_991 {
        return respond(
            StatusCode::BAD_REQUEST,
            json!({"code":"invalid_raw_cursor"}),
        );
    }
    let op = id.to_string();
    // The cursor limit above keeps this conversion within both SQLite and JS integer bounds.
    match read_raw(&root, &op, after as i64).await {
        Ok(Some(value)) => respond(StatusCode::OK, value),
        Ok(None) => respond(StatusCode::NOT_FOUND, json!({"code":"unknown_operation"})),
        _ => respond(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"code":"context_unavailable"}),
        ),
    }
}

#[derive(Deserialize)]
struct WorkerPage {
    #[serde(default)]
    after_generation: u32,
}

async fn worker_operations(
    State(root): State<PathBuf>,
    Path(attempt): Path<String>,
    Query(page): Query<WorkerPage>,
) -> Result<Response, ContextError> {
    let attempt = Uuid::parse_str(&attempt)
        .map_err(|_| error(StatusCode::BAD_REQUEST, "invalid_attempt_id"))?
        .to_string();
    let value = read_worker_operations(&root, &attempt, page.after_generation)
        .await
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "context_unavailable"))?
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "unknown_attempt"))?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(value)).into_response())
}
