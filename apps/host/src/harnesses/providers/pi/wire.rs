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
    // A leading upstream status is proof of the failure's origin. Never scan the text for
    // digits: a model name, path or identifier must not become a status classification.
    if let Some(status) = upstream_status(&message) {
        return match status {
            "401" | "403" | "407" => E::AuthRequired,
            // e.g. `524 status code (no body)`. Not a Host protocol fault and not a Worker
            // recovery timeout: the provider failed this request.
            _ => E::ProviderFailed,
        };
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
        return E::AuthRequired;
    }
    E::Protocol
}

const UPSTREAM_STATUSES: [&str; 15] = [
    "400", "401", "403", "404", "407", "408", "409", "422", "429", "500", "502", "503", "504",
    "524", "529",
];

/// `524 …`, `Error: 524: …`, `HTTP 524`, `HTTP/1.1 524 …` and nothing else.
fn upstream_status(message: &str) -> Option<&str> {
    let mut text = message.trim_start();
    for _ in 0..2 {
        let mut stripped = false;
        for prefix in ["error", "http/1.1", "http/2", "http"] {
            if let Some(rest) = text.strip_prefix(prefix) {
                text = rest.trim_start_matches(':').trim_start();
                stripped = true;
                break;
            }
        }
        if !stripped {
            break;
        }
    }
    let digits = text.get(..3)?;
    let status = UPSTREAM_STATUSES
        .into_iter()
        .find(|value| *value == digits)?;
    if text[3..].starts_with(|c: char| c.is_ascii_digit() || c.is_alphabetic()) {
        return None;
    }
    Some(status)
}

/// The retry lifecycle Pi reports for one model request inside a live session.
/// Every field is advisory: an unfamiliar shape degrades to an unknown budget.
pub(crate) struct Retry {
    pub(crate) attempt: u32,
    pub(crate) limit: Option<u32>,
    pub(crate) delay_ms: Option<u64>,
}

// Published retry progress is validated by the Client; keep it inside that range.
fn count(value: &Value) -> Option<u32> {
    value
        .as_u64()
        .filter(|n| (1..=512).contains(n))
        .map(|n| n as u32)
}

pub(crate) fn retry_started(event: &Value) -> Retry {
    Retry {
        attempt: count(&event["attempt"]).unwrap_or(1),
        limit: count(&event["maxAttempts"]),
        delay_ms: event["delayMs"].as_u64(),
    }
}

pub(crate) fn retry_recovered(event: &Value) -> bool {
    event["success"] == true
}

/// The trace boundary for a turn this reader ends itself, without a final Pi frame.
pub(super) fn settled(t: &crate::db::conversation_context::raw::Trace) {
    t.record(
        "adapter",
        "runtime_to_host",
        "turn_end",
        "settled",
        None,
        None,
        &serde_json::json!({"type":"agent_end"}),
    );
}

/// Only called while consuming this process's one offered prompt, never during get_state,
/// checkpoint validation or shutdown. Do not copy Pi's embedded message snapshot: it can
/// carry entire prior messages, tool results and private thought/signature fields.
pub(super) fn observe(
    t: &crate::db::conversation_context::raw::Trace,
    e: &Value,
    explicit_settle: bool,
    retry: bool,
    pending: bool,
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
            let stop = m["stopReason"].as_str();
            if stop == Some("error") && error(&m["errorMessage"]) == E::AuthRequired {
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
            // With native retry enabled a provider error is provisional: the harness may
            // retry this model request in the same session, so only the true settlement
            // below closes the trace boundary and the Inspector shows no spurious turn end.
            let (kind, stop) = if stop == Some("error") {
                (
                    if retry { "runtime_event" } else { "turn_end" },
                    json!("error"),
                )
            } else {
                (
                    if stop == Some("aborted") {
                        "turn_end"
                    } else {
                        "runtime_event"
                    },
                    json!(stop),
                )
            };
            (
                kind,
                json!({"type":label,"message":{"role":"assistant","stopReason":stop,"content":content,
                    "detail":error_detail(&m["errorMessage"])}}),
            )
        }
        "agent_end" if explicit_settle || (retry && pending) => {
            ("runtime_event", json!({"type":label}))
        }
        "agent_end" | "agent_settled" => ("turn_end", json!({"type":label})),
        "auto_retry_start" => {
            let retry = retry_started(e);
            (
                "runtime_event",
                json!({"type":label,"attempt":retry.attempt,"maxAttempts":retry.limit,
                    "delayMs":retry.delay_ms,"detail":error_detail(&e["errorMessage"])}),
            )
        }
        "auto_retry_end" => (
            "runtime_event",
            json!({"type":label,"success":retry_recovered(e),"attempt":count(&e["attempt"]),
                "detail":error_detail(&e["finalError"])}),
        ),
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

    #[test]
    fn proven_upstream_status_is_a_provider_failure_not_a_protocol_fault() {
        assert_eq!(
            super::error(&json!("524 status code (no body)")),
            E::ProviderFailed
        );
        assert_eq!(super::error(&json!("HTTP 524")), E::ProviderFailed);
        assert_eq!(
            super::error(&json!("Error: 529: {\"message\":\"overloaded\"}")),
            E::ProviderFailed
        );
        // Authentication keeps its actionable outcome, including bare statuses.
        assert_eq!(
            super::error(&json!("401 status code (no body)")),
            E::AuthRequired
        );
        assert_eq!(super::error(&json!("invalid api key")), E::AuthRequired);
        // Only a leading status classifies. Text that merely contains digits stays a protocol
        // fault, so a model name or path cannot be read as an upstream status.
        assert_eq!(
            super::error(&json!("the model gpt-4o 524 is unavailable")),
            E::Protocol
        );
        assert_eq!(
            super::error(&json!("/tmp/524/pi failed unexpectedly")),
            E::Protocol
        );
        assert_eq!(
            super::error(&json!("the model does not exist")),
            E::Protocol
        );
        assert_eq!(super::error(&json!("5240 unexpected")), E::Protocol);
    }

    #[test]
    fn retry_progress_degrades_when_the_harness_omits_fields() {
        let start = super::retry_started(&json!({
            "type":"auto_retry_start","attempt":2,"maxAttempts":3,"delayMs":4000
        }));
        assert_eq!(
            (start.attempt, start.limit, start.delay_ms),
            (2, Some(3), Some(4000))
        );
        let unknown = super::retry_started(&json!({"type":"auto_retry_start"}));
        assert_eq!(
            (unknown.attempt, unknown.limit, unknown.delay_ms),
            (1, None, None)
        );
        // Out-of-range counts stay unknown instead of being published as progress.
        let bad = super::retry_started(&json!({"attempt":0,"maxAttempts":4096,"delayMs":-1}));
        assert_eq!((bad.attempt, bad.limit, bad.delay_ms), (1, None, None));
        assert!(super::retry_recovered(
            &json!({"type":"auto_retry_end","success":true})
        ));
        assert!(!super::retry_recovered(&json!({
            "type":"auto_retry_end","success":false,"finalError":"524"
        })));
    }
}
