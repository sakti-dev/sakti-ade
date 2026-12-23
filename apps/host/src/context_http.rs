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
use reylo::sqlx::{self, Connection as _, SqliteConnection};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::db::{self, Policy, conversation_context::queries};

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
    let value = read_context(root, &operation, page.after_tool.unwrap_or_default())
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
    match read_raw(root, &op, after as i64).await {
        Ok(Some(value)) => respond(StatusCode::OK, value),
        Ok(None) => respond(StatusCode::NOT_FOUND, json!({"code":"unknown_operation"})),
        _ => respond(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"code":"context_unavailable"}),
        ),
    }
}

async fn read_raw(root: PathBuf, op: &str, after: i64) -> sqlx::Result<Option<Value>> {
    let mut db = db::connect_sqlite(&root.join("host.sqlite3"), Policy::Observation).await?;
    let mut tx = db.begin().await?;
    let result = if let Some(page) = db::conversation_context::raw::page(&mut tx, op, after).await?
    {
        Some(page)
    } else {
        // Use saved inputs and operation identities for known turns without captures.
        queries::raw_known::Query { operation_id: op }
            .run(&mut *tx)
            .await?
            .map(|row| {
                let name = row.runtime.as_deref();
                let runtime = name.filter(|v| matches!(*v, "pi" | "codex" | "mistral-vibe"));
                let status = if name.is_some() && runtime.is_none() {
                    "unsupported"
                } else {
                    "not_recorded"
                };
                json!({"operation_id":op,"runtime":runtime,"capture_status":status,"events":[],"next_after":null})
            })
    };
    tx.commit().await?;
    Ok(result)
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
    let load = async {
        let mut db = db::connect_sqlite(&root.join("host.sqlite3"), Policy::Observation).await?;
        read_worker_operations(&mut db, &attempt, page.after_generation).await
    };
    let value = load
        .await
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "context_unavailable"))?
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "unknown_attempt"))?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(value)).into_response())
}

async fn read_worker_operations(
    db: &mut SqliteConnection,
    attempt: &str,
    after: u32,
) -> sqlx::Result<Option<Value>> {
    let attempt_exists = queries::worker_attempt_exists::Query {
        attempt_id: attempt,
    }
    .run(&mut *db)
    .await?
    .is_some();
    if !attempt_exists {
        return Ok(None);
    }
    const LIMIT: usize = 64;
    let mut operations = queries::worker_operations::Query {
        attempt_id: attempt,
        after: i64::from(after),
        limit: LIMIT as i64 + 1,
    }
    .run(db)
    .await?;
    let next = if operations.len() > LIMIT {
        operations.pop();
        operations.last().map(|row| row.generation)
    } else {
        None
    };
    let operations = operations
        .into_iter()
        .map(|row| {
            let operation = row
                .operation_id
                .ok_or_else(|| sqlx::Error::Decode(Box::new(sqlx::error::UnexpectedNullError)))?;
            let generation = u32::try_from(row.generation)
                .map_err(|error| sqlx::Error::Decode(Box::new(error)))?;
            Ok(json!({"operation_id":operation,"generation":generation}))
        })
        .collect::<sqlx::Result<Vec<_>>>()?;
    Ok(Some(
        json!({"operations":operations,"next_after_generation":next}),
    ))
}

const TOOL_PAGE: usize = 16;

async fn read_context(root: PathBuf, operation: &str, after: i64) -> sqlx::Result<Option<Value>> {
    let mut db = db::connect_sqlite(&root.join("host.sqlite3"), Policy::Observation).await?;
    let mut tx = db.begin().await?;
    let query = queries::transcript::Query {
        operation_id: operation,
    };
    let transcript = query
        .run(&mut *tx)
        .await?
        .map(|row| decode(&row.transcript))
        .transpose()?;
    let input = queries::prepared_input::Query {
        operation_id: operation,
    }
    .run(&mut *tx)
    .await?
    .map(|row| decode(&row.prepared_input))
    .transpose()?;
    if transcript.is_none() && input.is_none() {
        return Ok(None);
    }

    let mut tools = queries::context_tools::Query {
        operation_id: operation,
        after,
        limit: TOOL_PAGE as i64 + 1,
    }
    .run(&mut *tx)
    .await?;
    let next = if tools.len() > TOOL_PAGE {
        tools.pop();
        tools.last().map(|row| row.ordinal)
    } else {
        None
    };
    let tools = tools
        .into_iter()
        .map(|row| decode(&row.tool))
        .collect::<sqlx::Result<Vec<_>>>()?;
    let worker_activity = queries::worker_activity::Query {
        operation_id: operation,
    }
    .run(&mut *tx)
    .await?
    .map(|row| decode(&row.worker_activity))
    .transpose()?;
    tx.commit().await?;
    Ok(Some(json!({
        "operation_id": operation,
        "transcript": transcript,
        "prepared_input": input,
        "sakti_tool_calls": tools,
        "next_after_tool": next,
        "worker_activity": worker_activity,
    })))
}

fn decode(raw: &str) -> sqlx::Result<Value> {
    serde_json::from_str(raw).map_err(|error| sqlx::Error::Decode(Box::new(error)))
}
