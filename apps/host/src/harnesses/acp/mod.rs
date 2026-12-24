//! One bounded JSON-RPC conversation with no delegated fs, terminal or MCP capabilities.

pub(super) mod session;
use sakti_protocol::{CodemodeWsEvent, RetryOwner};
use sakti_runtime_contract::RunErrorCode as Code;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout},
    time::{Duration, timeout},
};

pub(super) struct Rpc {
    pub(super) trace: Option<crate::db::conversation_context::raw::AdapterTrace>,
    trace_request: Option<u64>,
    prompt_request: Option<u64>,
    retries: u32,
    bridge_mirrors: std::collections::BTreeSet<String>,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    next: u64,
    pub options: Option<Value>,
    pub model: Option<String>,
    pub usage: Option<Value>,
    pub session_id: Option<String>,
    pub tools: Option<super::toolkits::Session>,
    // Counts tool-call updates in this prompt. ACP names no message boundary, so
    // the adapter treats visible text after the last tool call as the candidate
    // final message and earlier text as narration.
    pub tool_updates: usize,
}
impl Rpc {
    pub fn new(i: ChildStdin, o: ChildStdout) -> Self {
        Self {
            trace: None,
            trace_request: None,
            prompt_request: None,
            retries: 0,
            bridge_mirrors: Default::default(),
            input: i,
            output: BufReader::new(o),
            next: 0,
            options: None,
            model: None,
            usage: None,
            session_id: None,
            tools: None,
            tool_updates: 0,
        }
    }
    pub async fn send(&mut self, msg: &Value) -> Result<(), Code> {
        let mut bytes = serde_json::to_vec(msg).map_err(|_| Code::Protocol)?;
        if bytes.len() > 1024 * 1024 {
            return Err(Code::Protocol);
        }
        bytes.push(b'\n');
        self.input
            .write_all(&bytes)
            .await
            .map_err(|_| Code::Protocol)
    }
    pub async fn start(&mut self, method: &str, params: Value) -> Result<u64, Code> {
        self.next += 1;
        let id = self.next;
        let frame = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        self.send(&frame).await?;
        self.trace_request = None;
        self.prompt_request = (method == "session/prompt").then_some(id);
        self.retries = 0;
        self.bridge_mirrors.clear();
        self.tool_updates = 0;
        if method == "session/prompt"
            && let Some(t) = &self.trace
        {
            self.trace_request = Some(id);
            t.record(
                "adapter",
                "host_to_runtime",
                "prompt",
                method,
                None,
                frame.get("id"),
                &frame,
            );
        }
        Ok(id)
    }
    pub async fn next(&mut self, id: u64) -> Result<Frame, Code> {
        let mut buf = Vec::new();
        loop {
            let b = self.output.fill_buf().await.map_err(|_| Code::Protocol)?;
            if b.is_empty() {
                return Err(Code::Protocol);
            }
            let lf = b.iter().position(|x| *x == b'\n');
            let len = lf.unwrap_or(b.len());
            if len + buf.len() > 1024 * 1024 {
                return Err(Code::Protocol);
            }
            buf.extend_from_slice(&b[..len]);
            self.output.consume(len + usize::from(lf.is_some()));
            if lf.is_some() {
                break;
            }
        }
        let msg: Value = serde_json::from_slice(&buf).map_err(|_| Code::Protocol)?;
        if msg["jsonrpc"] != "2.0" {
            return Err(Code::Protocol);
        }
        if let Some(m) = msg.get("method") {
            let m = m.as_str().ok_or(Code::Protocol)?;
            if let Some(peer_id) = msg.get("id") {
                if !peer_id.is_i64()
                    && !peer_id.is_u64()
                    && !peer_id
                        .as_str()
                        .is_some_and(|s| !s.is_empty() && s.len() <= 128)
                {
                    return Err(Code::Protocol);
                }
                let resp = if m == "session/request_permission" {
                    json!({"jsonrpc":"2.0","id":peer_id,"result":{"outcome":{"outcome":"cancelled"}}})
                } else if let Some(tools) = &mut self.tools
                    && super::toolkits::Session::supports(m)
                {
                    tools.respond(peer_id, m, &msg["params"], &buf).await
                } else {
                    json!({"jsonrpc":"2.0","id":peer_id,"error":{"code":-32601,"message":"Method not supported"}})
                };
                let permission = m == "session/request_permission"
                    && self.trace_request == Some(id)
                    && self.session_id.is_some()
                    && msg["params"]["sessionId"].as_str() == self.session_id.as_deref();
                if permission && let Some(t) = &self.trace {
                    t.record("adapter","runtime_to_host","permission",m,None,Some(peer_id),
                      &json!({"method":m,"sessionId":msg["params"]["sessionId"],"toolCallId":msg["params"]["toolCall"]["toolCallId"]}));
                }
                self.send(&resp).await?;
                if permission && let Some(t) = &self.trace {
                    t.record(
                        "adapter",
                        "host_to_runtime",
                        "permission",
                        m,
                        None,
                        Some(peer_id),
                        &resp,
                    );
                }
            } else if m == "_session/retrying"
                && self.prompt_request == Some(id)
                && self.session_id.is_some()
                && msg["params"]["sessionId"].as_str() == self.session_id.as_deref()
                && msg["params"]["category"].is_string()
            {
                // Vibe 3.2.1 reports category and detail, without a limit or delay.
                self.retries = self.retries.saturating_add(1).min(512);
                let detail = msg["params"]["detail"]
                    .as_str()
                    .map(crate::db::conversation_context::raw::diagnostic_text);
                tracing::info!(
                    event = "provider_retry_waiting",
                    provider = "mistral-vibe",
                    attempt = self.retries,
                    cause = detail.as_deref(),
                );
                if let Some(t) = &self.trace {
                    t.record(
                        "adapter",
                        "runtime_to_host",
                        "runtime_event",
                        m,
                        None,
                        None,
                        &json!({"attempt": self.retries, "detail": detail}),
                    );
                }
                super::turn::emit_retry(CodemodeWsEvent::RetryWaiting {
                    owner: RetryOwner::Provider,
                    attempt: self.retries,
                    limit: None,
                    delay_ms: None,
                });
            } else if m == "session/update"
                && self.session_id.is_some()
                && msg["params"]["sessionId"].as_str() == self.session_id.as_deref()
            {
                let u = &msg["params"]["update"];
                if self.trace_request == Some(id)
                    && let Some(t) = &self.trace
                {
                    observe_update(t, &msg, &mut self.bridge_mirrors);
                }
                match u["sessionUpdate"].as_str() {
                    Some("config_option_update") => self.options = Some(u["configOptions"].clone()),
                    Some("current_model_update") => {
                        self.model = u["currentModelId"].as_str().map(str::to_owned)
                    }
                    Some("usage_update") => {
                        if let Some(usage) = crate::db::conversation_context::acp_usage(u) {
                            self.usage = Some(usage);
                        }
                    }
                    Some("agent_message_chunk") if u["content"]["type"] == "text" => {
                        self.finish_retry();
                        return Ok(Frame::Text(
                            u["content"]["text"]
                                .as_str()
                                .ok_or(Code::Protocol)?
                                .to_owned(),
                        ));
                    }
                    Some("tool_call" | "tool_call_update") => {
                        self.tool_updates = self.tool_updates.saturating_add(1)
                    }
                    _ => {}
                }
            }
            return Ok(Frame::Other);
        }
        if msg["id"].as_u64() != Some(id) {
            return Err(Code::Protocol);
        }
        if self.prompt_request.take() == Some(id) {
            self.finish_retry();
        }
        if self.trace_request == Some(id) {
            self.trace_request = None;
            if let Some(t) = &self.trace {
                if let Some(reason) = msg["result"]["stopReason"].as_str() {
                    t.record(
                        "adapter",
                        "runtime_to_host",
                        "turn_end",
                        "session/prompt",
                        None,
                        msg.get("id"),
                        &json!({"jsonrpc":"2.0","id":id,"result":{"stopReason":reason}}),
                    );
                } else if let Some(code) =
                    msg["error"]["code"].as_i64().filter(|code| *code != -32000)
                {
                    t.record(
                        "adapter",
                        "runtime_to_host",
                        "turn_end",
                        "session/prompt error",
                        None,
                        msg.get("id"),
                        &json!({"jsonrpc":"2.0","id":id,"error":{"code":code}}),
                    );
                }
            }
        }
        match (msg.get("result"), msg.get("error")) {
            (Some(v), None) if v.is_object() => Ok(Frame::Result(v.clone())),
            (None, Some(e)) if e["code"].as_i64() == Some(-32000) => Err(Code::AuthRequired),
            _ => Err(Code::Protocol),
        }
    }
    fn finish_retry(&mut self) {
        if std::mem::take(&mut self.retries) != 0 {
            super::turn::emit_retry(CodemodeWsEvent::RetryFinished);
        }
    }
    pub async fn call(&mut self, method: &str, params: Value) -> Result<Value, Code> {
        let id = self.start(method, params).await?;
        loop {
            if let Frame::Result(v) = self.next(id).await? {
                return Ok(v);
            }
        }
    }
    pub async fn initialize(&mut self) -> Result<Value, Code> {
        let v=self.call("initialize",json!({"protocolVersion":1,"clientCapabilities":{},"clientInfo":{"name":"sakti-host","version":env!("CARGO_PKG_VERSION")}})).await?;
        if v["protocolVersion"].as_u64() != Some(1) {
            return Err(Code::Protocol);
        }
        Ok(v)
    }
    pub async fn cancel(&mut self) {
        if let Some(id) = self.session_id.clone() {
            let _ = timeout(
                Duration::from_millis(100),
                self.send(
                    &json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":id}}),
                ),
            )
            .await;
        }
    }
}
pub(super) enum Frame {
    Other,
    Text(String),
    Result(Value),
}

fn observe_update(
    t: &crate::db::conversation_context::raw::Trace,
    msg: &Value,
    mirrors: &mut std::collections::BTreeSet<String>,
) {
    let p = &msg["params"];
    let u = &p["update"];
    let Some(tag) = u["sessionUpdate"].as_str() else {
        return;
    };
    let (kind, mut update) = match tag {
        "agent_message_chunk"
            if u["content"]["type"] == "text" && u["content"]["text"].is_string() =>
        {
            (
                "assistant_delta",
                json!({"content":{"type":"text","text":u["content"]["text"]}}),
            )
        }
        "tool_call" | "tool_call_update" => {
            // A provider notification is not proof of a Host-granted call. MCP owns the
            // authoritative outer call/result; omit its provider mirror when named.
            let id = u["toolCallId"].as_str().filter(|s| s.len() <= 128);
            if u["title"]
                .as_str()
                .is_some_and(|s| s.contains("sakti_codemode"))
            {
                if let Some(id) = id
                    && mirrors.len() < 128
                {
                    mirrors.insert(id.into());
                }
                return;
            }
            if id.is_some_and(|s| mirrors.contains(s)) {
                return;
            }
            // An unnamed update cannot be attributed to a native tool if the mirror budget filled.
            if tag == "tool_call_update" && mirrors.len() >= 128 && u.get("title").is_none() {
                return;
            }
            let mut v = json!({});
            for k in [
                "toolCallId",
                "title",
                "kind",
                "status",
                "rawInput",
                "rawOutput",
            ] {
                if let Some(x) = u.get(k) {
                    v[k] = x.clone()
                }
            }
            (
                if tag == "tool_call" {
                    "tool_call"
                } else if matches!(u["status"].as_str(), Some("completed" | "failed")) {
                    "tool_result"
                } else {
                    "runtime_event"
                },
                v,
            )
        }
        _ => return,
    };
    update["sessionUpdate"] = json!(tag);
    t.record(
        "adapter",
        "runtime_to_host",
        kind,
        tag,
        None,
        u.get("toolCallId"),
        &json!({"method":"session/update","params":{"sessionId":p["sessionId"],"update":update}}),
    );
}
