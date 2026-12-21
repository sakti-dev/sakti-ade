//! Evidence produced by Sakti at the adapter boundary. Provider-native
//! history, authentication data, and complete RPC frames are outside this store.
#[path = "raw_context.rs"]
pub(crate) mod raw;

use std::path::{Path, PathBuf};

use rusqlite::{Transaction, params};
use sakti_protocol::AgentConfiguration;
use serde_json::Value;

use super::{Policy, activity::now, open};

pub(crate) fn install(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(include_str!(
        "../../sql/migrations/startup-conversation-context.sql"
    ))?;
    tx.execute(
        "UPDATE conversation_context_tools SET status='interrupted' WHERE status='running'",
        [],
    )?;
    tx.prepare("SELECT operation_id,purpose,captured_ms,selection,effective_model,instructions,input,usage FROM conversation_context_inputs")?;
    tx.prepare("SELECT input_ordinal,tool,started_ms,ended_ms,arguments,result,status FROM conversation_context_tools")?;
    tx.prepare("SELECT input_ordinal,instruction_delivery,instruction_refresh_reason,session_transition FROM conversation_context_delivery")?;
    tx.prepare("SELECT operation_id,runtime,closed FROM context_raw_operations")?;
    tx.prepare("SELECT operation_id,seq,event FROM context_raw_events")?;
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
    let operation = operation.to_owned();
    let selection = serde_json::to_string(config).expect("configuration contains only strings");
    let effective_model = effective_model
        .filter(|model| !model.is_empty() && model.len() <= 512)
        .map(str::to_owned);
    let instructions = instructions.map(str::to_owned);
    let input = bounded_json(input, INPUT_LIMIT);
    let saved = tokio::task::spawn_blocking(move || {
        if !path.try_exists()? {
            return Ok::<_, Box<dyn std::error::Error + Send + Sync>>(());
        }
        let mut db = open(path, Policy::Worker)?;
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO conversation_context_inputs
                (operation_id,purpose,captured_ms,selection,effective_model,instructions,input)
             VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![
                operation,
                purpose,
                now(),
                selection,
                effective_model,
                instructions,
                input
            ],
        )?;
        if let Some(delivery) = delivery {
            tx.execute(
                "INSERT INTO conversation_context_delivery(input_ordinal,instruction_delivery,instruction_refresh_reason,session_transition) VALUES(?1,?2,?3,?4)",
                params![tx.last_insert_rowid(), delivery.kind, delivery.refresh_reason, delivery.transition],
            )?;
        }
        tx.commit()?;
        Ok(())
    })
    .await;
    if !matches!(saved, Ok(Ok(()))) {
        tracing::warn!(event = "conversation_context_input_write_failed", purpose);
    }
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
        let (operation, name) = (operation.to_owned(), name.to_owned());
        let arguments = bounded_json(arguments, TOOL_LIMIT);
        let saved = tokio::task::spawn_blocking(move || {
            let db = open(&path, Policy::Worker)?;
            let inserted = db.execute(
                "INSERT INTO conversation_context_tools
                    (input_ordinal,tool,started_ms,arguments,status)
                 SELECT ordinal,?2,?3,?4,'running' FROM conversation_context_inputs
                 WHERE operation_id=?1 ORDER BY ordinal DESC LIMIT 1",
                params![operation, name, now(), arguments],
            )?;
            Ok::<_, rusqlite::Error>((inserted != 0).then(|| Self {
                path,
                ordinal: db.last_insert_rowid(),
            }))
        })
        .await;
        match saved {
            Ok(Ok(call)) => call,
            _ => {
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
        let saved = tokio::task::spawn_blocking(move || {
            let db = open(self.path, Policy::Worker)?;
            db.execute(
                "UPDATE conversation_context_tools SET ended_ms=?1,result=?2,status=?3
                 WHERE ordinal=?4 AND status='running'",
                params![now(), result, status, self.ordinal],
            )
        })
        .await;
        if !matches!(saved, Ok(Ok(1))) {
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
    let operation = operation.to_owned();
    let saved = tokio::task::spawn_blocking(move || {
        if !path.try_exists()? {
            return Ok::<_, Box<dyn std::error::Error + Send + Sync>>(());
        }
        let db = open(path, Policy::Worker)?;
        db.execute(
            "UPDATE conversation_context_inputs SET usage=?2 WHERE ordinal=(
                 SELECT max(ordinal) FROM conversation_context_inputs WHERE operation_id=?1
             )",
            params![operation, usage.to_string()],
        )?;
        Ok(())
    })
    .await;
    if !matches!(saved, Ok(Ok(()))) {
        tracing::warn!(event = "conversation_context_usage_write_failed");
    }
}
