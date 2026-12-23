//! Read snapshots and pagination for runtime context.
use std::path::Path;

use reylo::sqlx::{self, Connection as _};
use serde_json::{Value, json};

use super::{Policy, connect_sqlite, queries, raw};

pub(super) async fn read_raw(root: &Path, op: &str, after: i64) -> sqlx::Result<Option<Value>> {
    let mut db = connect_sqlite(&root.join("host.sqlite3"), Policy::Observation).await?;
    let mut tx = db.begin().await?;
    let result = if let Some(page) = raw::page(&mut tx, op, after).await? {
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

pub(super) async fn read_worker_operations(
    root: &Path,
    attempt: &str,
    after: u32,
) -> sqlx::Result<Option<Value>> {
    let mut db = connect_sqlite(&root.join("host.sqlite3"), Policy::Observation).await?;
    let attempt_exists = queries::worker_attempt_exists::Query {
        attempt_id: attempt,
    }
    .run(&mut db)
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
    .run(&mut db)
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

pub(super) async fn read_context(
    root: &Path,
    operation: &str,
    after: i64,
) -> sqlx::Result<Option<Value>> {
    let mut db = connect_sqlite(&root.join("host.sqlite3"), Policy::Observation).await?;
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
