//! Bounded JSONL transport shared by the Pi role adapters.
use sakti_runtime_contract::RunErrorCode as E;
use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

const FRAME_LIMIT: usize = 1024 * 1024;

#[derive(Default)]
pub(crate) struct Budget {
    frames: usize,
    bytes: usize,
}

impl Budget {
    pub(crate) async fn read(
        &mut self,
        output: &mut (impl AsyncBufRead + Unpin),
    ) -> Result<Vec<u8>, E> {
        self.frames += 1;
        let mut line = Vec::new();
        loop {
            let block = output.fill_buf().await.map_err(|_| E::Protocol)?;
            if block.is_empty() {
                return Err(E::Protocol);
            }
            let newline = block.iter().position(|byte| *byte == b'\n');
            let count = newline.unwrap_or(block.len());
            self.bytes += count + usize::from(newline.is_some());
            if self.frames > 16384
                || self.bytes > 16 * FRAME_LIMIT
                || line.len() + count > FRAME_LIMIT
            {
                return Err(E::ReplyTooLarge);
            }
            line.extend_from_slice(&block[..count]);
            output.consume(count + usize::from(newline.is_some()));
            if newline.is_some() {
                return Ok(line);
            }
        }
    }
}

pub(crate) async fn send(input: &mut (impl AsyncWrite + Unpin), value: &Value) -> Result<(), E> {
    let mut bytes = serde_json::to_vec(value).map_err(|_| E::Protocol)?;
    if bytes.len() > FRAME_LIMIT {
        return Err(E::UnsupportedConfiguration);
    }
    bytes.push(b'\n');
    input.write_all(&bytes).await.map_err(|_| E::Protocol)
}

pub(crate) fn error(value: &Value) -> E {
    let message = value.as_str().unwrap_or_default().to_ascii_lowercase();
    if [
        "no api key",
        "authentication failed",
        "unauthorized",
        "invalid api key",
    ]
    .iter()
    .any(|hint| message.contains(hint))
    {
        E::AuthRequired
    } else {
        E::Protocol
    }
}

/// Only called while consuming this process's one offered prompt, never during get_state,
/// checkpoint validation or shutdown. Do not copy Pi's embedded message snapshot: it can
/// carry entire prior messages, tool results and private thought/signature fields.
pub(super) fn observe(
    t: &crate::db::conversation_context::raw::Trace,
    e: &Value,
    explicit_settle: bool,
    state: &Value,
) {
    use serde_json::json;
    let Some(label) = e["type"].as_str() else {
        return;
    };
    let (kind, v) = match label {
        "message_update"
            if e["assistantMessageEvent"]["type"] == "text_delta"
                && e["assistantMessageEvent"]["delta"].is_string() =>
        {
            (
                "assistant_delta",
                json!({"type":label,"assistantMessageEvent":{"type":"text_delta","delta":e["assistantMessageEvent"]["delta"]}}),
            )
        }
        "message_end"
            if e["message"]["role"] == "assistant"
                && e["message"]["model"] == state["model"]["id"]
                && e["message"]["provider"] == state["model"]["provider"] =>
        {
            let m = &e["message"];
            if m["stopReason"] == "error" && error(&m["errorMessage"]) == E::AuthRequired {
                return;
            }
            let content: Vec<_> = m["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|b| {
                    if b["type"] == "text" {
                        Some(json!({"type":"text","text":b["text"].as_str()?}))
                    } else {
                        None
                    }
                })
                .collect();
            (
                if matches!(m["stopReason"].as_str(), Some("error" | "aborted")) {
                    "turn_end"
                } else {
                    "runtime_event"
                },
                json!({"type":label,"message":{"role":"assistant","stopReason":m["stopReason"],"content":content}}),
            )
        }
        "agent_end" if explicit_settle => ("runtime_event", json!({"type":label})),
        "agent_end" | "agent_settled" => ("turn_end", json!({"type":label})),
        "tool_call" | "tool_execution_start" | "tool_execution_end"
            if e["toolName"] != "sakti_codemode" && e["toolName"].is_string() =>
        {
            let mut v = json!({"type":label,"toolName":e["toolName"]});
            for k in ["args", "isError", "result"] {
                if let Some(x) = e.get(k) {
                    v[k] = x.clone();
                }
            }
            (
                if label == "tool_execution_end" {
                    "tool_result"
                } else {
                    "tool_call"
                },
                v,
            )
        }
        _ => return,
    };
    t.record(
        "adapter",
        "runtime_to_host",
        kind,
        label,
        None,
        e.get("toolCallId"),
        &v,
    )
}
