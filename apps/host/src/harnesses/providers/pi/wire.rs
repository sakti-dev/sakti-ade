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

pub(super) fn error_detail(value: &Value) -> Option<String> {
    let raw = value.as_str()?.trim();
    if raw.is_empty() {
        return None;
    }
    let (prefix, body) = raw
        .split_once('{')
        .map_or((raw, ""), |(prefix, _)| (prefix, &raw[prefix.len()..]));
    let format = crate::db::conversation_context::raw::diagnostic_text;
    if let Ok(parsed) = serde_json::from_str::<Value>(body) {
        let error = parsed.get("error").unwrap_or(&parsed);
        let status = prefix
            .trim_end_matches(|c: char| c.is_whitespace() || c == ':')
            .rsplit_once(' ')
            .map_or_else(|| prefix.trim().trim_end_matches(':'), |(_, code)| code);
        let status = status.trim();
        let mut parts = Vec::new();
        if status.len() == 3 && status.bytes().all(|byte| byte.is_ascii_digit()) {
            parts.push(status.to_owned());
        }
        if let Some(code) = error["code"].as_str().filter(|code| {
            code.len() <= 64
                && code
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        }) {
            parts.push(format(code));
        }
        if let Some(message) = error["message"].as_str() {
            parts.push(format(message));
        }
        return (!parts.is_empty()).then(|| parts.join(" · "));
    }
    Some(format(raw))
}

pub(crate) fn error(value: &Value) -> E {
    let message = value.as_str().unwrap_or_default().to_ascii_lowercase();
    if message.contains("subscription_inactive") {
        return E::SubscriptionInactive;
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn error_details_keep_useful_text_without_private_fields_or_secrets() {
        let structured = json!(
            r#"Error: 403: {"code":"subscription_inactive","message":"Your subscription is inactive or expired.","param":"private"}"#
        );
        assert_eq!(
            error_detail(&structured).as_deref(),
            Some("403 · subscription_inactive · Your subscription is inactive or expired.")
        );
        assert_eq!(
            error_detail(&json!("Server is busy")).as_deref(),
            Some("Server is busy")
        );
        assert_eq!(
            error_detail(&json!("Token: secret value")).as_deref(),
            Some("[redacted]")
        );
        let capped = error_detail(&json!("é".repeat(600))).unwrap();
        assert!(capped.ends_with('…') && capped.len() <= 1027);
    }

    #[test]
    fn subscription_error_is_distinct_from_auth_and_protocol_errors() {
        let error = json!(
            r#"403: {"code":"subscription_inactive","message":"Your subscription is inactive or expired.","type":"subscription_error"}"#
        );
        assert_eq!(super::error(&error), E::SubscriptionInactive);
        assert_eq!(super::error(&json!("invalid api key")), E::AuthRequired);
        assert_eq!(super::error(&json!("malformed RPC response")), E::Protocol);
    }
}
