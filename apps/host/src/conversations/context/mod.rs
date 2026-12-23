//! Evidence produced by Sakti at the adapter boundary. Provider-native
//! history, authentication data, and complete RPC frames are outside this store.
//!
//! Capture, raw event persistence, read snapshots and their HTTP adapter share
//! this owner. The generated query set is private to the module.
#[rustfmt::skip]
#[allow(dead_code, unused_imports, reason = "Standalone fixtures use a subset of the generated queries")]
#[allow(clippy::clone_on_copy, reason = "Reylo 0.13 clones borrowed query parameters")]
#[path = "context_queries.rs"]
mod queries;

pub(crate) mod http;
pub(crate) mod raw;
mod store;

use std::path::{Path, PathBuf};

use reylo::sqlx::{self, Connection as _, SqliteConnection};
use sakti_protocol::AgentConfiguration;
use serde_json::Value;

use super::{Policy, activity::now, connect_sqlite};

#[cfg(test)]
pub(crate) async fn install_sqlx(db: &mut SqliteConnection) -> sqlx::Result<()> {
    sqlx::raw_sql(include_str!(
        "../../../tests/fixtures/schema/conversation-context.sql"
    ))
    .execute(&mut *db)
    .await?;
    sqlx::query(
        "UPDATE conversation_context_tools SET status='interrupted' WHERE status='running'",
    )
    .execute(&mut *db)
    .await?;
    for probe in [
        "SELECT operation_id,purpose,captured_ms,selection,effective_model,instructions,input,usage FROM conversation_context_inputs LIMIT 0",
        "SELECT input_ordinal,tool,started_ms,ended_ms,arguments,result,status FROM conversation_context_tools LIMIT 0",
        "SELECT input_ordinal,instruction_delivery,instruction_refresh_reason,session_transition FROM conversation_context_delivery LIMIT 0",
        "SELECT operation_id,runtime,closed FROM context_raw_operations LIMIT 0",
        "SELECT operation_id,seq,event FROM context_raw_events LIMIT 0",
    ] {
        sqlx::query(probe).fetch_optional(&mut *db).await?;
    }
    Ok(())
}

// A Worker prompt is at most 256 KiB before JSON escaping. A single
// ASCII control byte can occupy six bytes inside a serialized JSON string.
const INPUT_LIMIT: usize = 6 * 256 * 1024 + 2;
const TOOL_LIMIT: usize = 32 * 1024;

fn bounded_json(value: &Value, limit: usize) -> Option<String> {
    let json = value.to_string();
    (json.len() <= limit).then_some(json)
}

pub(crate) async fn input(
    root: &Path,
    operation: &str,
    purpose: &'static str,
    config: &AgentConfiguration,
    effective_model: Option<&str>,
    instructions: Option<&str>,
    input: &Value,
) {
    capture(
        root,
        operation,
        purpose,
        config,
        effective_model,
        instructions,
        input,
        None,
    )
    .await;
}

pub(crate) struct Delivery {
    pub kind: &'static str,
    pub refresh_reason: Option<&'static str>,
    pub transition: &'static str,
}

#[allow(
    clippy::too_many_arguments,
    reason = "Additive adapter evidence shares one atomic capture"
)]
pub(crate) async fn capture(
    root: &Path,
    operation: &str,
    purpose: &'static str,
    config: &AgentConfiguration,
    effective_model: Option<&str>,
    instructions: Option<&str>,
    input: &Value,
    delivery: Option<Delivery>,
) {
    let path = root.join("host.sqlite3");
    let selection = serde_json::to_string(config).expect("configuration contains only strings");
    let effective_model = effective_model.filter(|model| !model.is_empty() && model.len() <= 512);
    let input = bounded_json(input, INPUT_LIMIT);
    let saved = async {
        let Some(mut db) = capture_connection(&path).await? else {
            return Ok(());
        };
        let mut tx = db.begin().await?;
        let row = queries::insert_input::Query {
            operation_id: operation,
            purpose,
            captured_ms: timestamp()?,
            selection: &selection,
            effective_model,
            instructions,
            input: input.as_deref(),
        }
        .run(&mut *tx)
        .await?;
        if let Some(delivery) = delivery {
            queries::insert_delivery::Query {
                input_ordinal: row.ordinal,
                instruction_delivery: delivery.kind,
                instruction_refresh_reason: delivery.refresh_reason,
                session_transition: delivery.transition,
            }
            .run(&mut *tx)
            .await?;
        }
        tx.commit().await
    }
    .await;
    if saved.is_err() {
        tracing::warn!(event = "conversation_context_input_write_failed", purpose);
    }
}

// Some adapters run without a Host database, including the standalone runtime fixtures.
async fn capture_connection(path: &Path) -> sqlx::Result<Option<SqliteConnection>> {
    match connect_sqlite(path, Policy::Worker).await {
        Ok(db) => Ok(Some(db)),
        Err(_) if matches!(path.try_exists(), Ok(false)) => Ok(None),
        Err(error) => Err(error),
    }
}

fn timestamp() -> sqlx::Result<i64> {
    i64::try_from(now()).map_err(|error| sqlx::Error::Encode(Box::new(error)))
}

pub(crate) struct ToolCall {
    path: PathBuf,
    ordinal: i64,
}

impl ToolCall {
    pub(crate) async fn start(
        root: &Path,
        operation: &str,
        name: &str,
        arguments: &Value,
    ) -> Option<Self> {
        let path = root.join("host.sqlite3");
        let arguments = bounded_json(arguments, TOOL_LIMIT);
        let saved = async {
            let mut db = connect_sqlite(&path, Policy::Worker).await?;
            let row = queries::start_tool::Query {
                tool: name,
                started_ms: timestamp()?,
                arguments: arguments.as_deref(),
                operation_id: operation,
            }
            .run(&mut db)
            .await?;
            Ok::<_, sqlx::Error>(row.map(|row| Self {
                path,
                ordinal: row.ordinal,
            }))
        }
        .await;
        match saved {
            Ok(call) => call,
            Err(_) => {
                tracing::warn!(event = "conversation_context_tool_start_failed");
                None
            }
        }
    }

    pub(crate) async fn finish(self, result: Option<&Value>) {
        let status = if result.is_none_or(|value| value.get("error").is_some()) {
            "failed"
        } else {
            "completed"
        };
        let result = result.and_then(|value| bounded_json(value, TOOL_LIMIT));
        let saved = async {
            let mut db = connect_sqlite(&self.path, Policy::Worker).await?;
            queries::finish_tool::Query {
                ended_ms: Some(timestamp()?),
                result: result.as_deref(),
                status,
                ordinal: self.ordinal,
            }
            .run(&mut db)
            .await
        }
        .await;
        if !matches!(saved, Ok(1)) {
            tracing::warn!(event = "conversation_context_tool_finish_failed");
        }
    }
}

/// Keep numeric telemetry only. A runtime frame can contain unrelated account
/// or session attributes alongside usage.
pub(crate) fn counters(source: &Value, names: &[&str]) -> Option<Value> {
    let values: serde_json::Map<String, Value> = names
        .iter()
        .filter_map(|&name| {
            source[name]
                .as_u64()
                .map(|count| (name.to_owned(), Value::from(count)))
        })
        .collect();
    (!values.is_empty()).then_some(Value::Object(values))
}

pub(crate) fn pi_usage(message: &Value, context_limit: Option<u64>) -> Option<Value> {
    let last = counters(
        &message["usage"],
        &["input", "output", "cacheRead", "cacheWrite", "totalTokens"],
    )?;
    Some(serde_json::json!({"source":"pi","last":last,"context_limit":context_limit}))
}

pub(crate) fn acp_usage(update: &Value) -> Option<Value> {
    let used = update["used"].as_u64()?;
    let limit = update["size"].as_u64()?;
    (limit != 0).then(|| {
        serde_json::json!({
            "source":"acp","used_tokens":used,"context_limit":limit,
        })
    })
}

pub(crate) async fn usage(root: &Path, operation: &str, usage: Value) {
    let path = root.join("host.sqlite3");
    let saved = async {
        let Some(mut db) = capture_connection(&path).await? else {
            return Ok(());
        };
        queries::update_usage::Query {
            usage: Some(&usage.to_string()),
            operation_id: operation,
        }
        .run(&mut db)
        .await?;
        Ok::<_, sqlx::Error>(())
    }
    .await;
    if saved.is_err() {
        tracing::warn!(event = "conversation_context_usage_write_failed");
    }
}
