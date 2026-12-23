//! One reader, one writer, one in-flight client request. Do not match a
//! reply by ID until the method-vs-reply envelope has been disambiguated.
use super::{Client, E, token};
use crate::worker_execution::native_resume::evidence::Unique;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    time::timeout,
};

const MAX_FRAME: usize = 4 * 1024 * 1024;
pub(crate) struct Wire<'a> {
    pub(crate) input: &'a mut (dyn AsyncWrite + Unpin + Send),
    pub(crate) output: &'a mut (dyn AsyncBufRead + Unpin + Send),
}

pub(super) enum Frame {
    Reply(Value),
    Request(Value),
    Notice(Value),
}

fn valid_id(id: &Value) -> bool {
    id.is_i64() || token(id).is_ok()
}

fn classify(frame: Value) -> Result<Frame, E> {
    if !frame.is_object() || frame.get("jsonrpc").is_some_and(|v| v != "2.0") {
        return Err(E::Protocol);
    }
    let result = frame.get("result").is_some();
    let error = frame.get("error").is_some();
    match (frame.get("method"), frame.get("id")) {
        (Some(method), id) if !result && !error => {
            token(method)?;
            match id {
                Some(id) if valid_id(id) => Ok(Frame::Request(frame)),
                Some(_) => Err(E::Protocol),
                None => Ok(Frame::Notice(frame)),
            }
        }
        (None, Some(id)) if valid_id(id) && result != error && frame.get("params").is_none() => {
            Ok(Frame::Reply(frame))
        }
        _ => Err(E::Protocol),
    }
}

impl Wire<'_> {
    pub(crate) async fn send(&mut self, frame: &Value) -> Result<(), E> {
        let mut data = serde_json::to_vec(frame).map_err(|_| E::Protocol)?;
        if data.len() > MAX_FRAME {
            return Err(E::Protocol);
        }
        data.push(b'\n');
        timeout(Duration::from_secs(5), async {
            self.input.write_all(&data).await?;
            self.input.flush().await
        })
        .await
        .map_err(|_| E::Timeout)?
        .map_err(|_| E::Protocol)
    }

    // Bound resident memory, not the number of inexpensive progress events.
    // Only an orderly post-terminal drain may accept EOF. Truncation and
    // oversized lines are fatal; never skip a possible lifecycle event.
    async fn frame(&mut self) -> Result<Option<Frame>, E> {
        let mut bytes = Vec::new();
        for _ in 0..=64 {
            bytes.clear();
            let n = (&mut *self.output)
                .take((MAX_FRAME + 2) as u64)
                .read_until(b'\n', &mut bytes)
                .await
                .map_err(|_| E::Protocol)?;
            if n == 0 {
                return Ok(None);
            }
            if bytes.pop() != Some(b'\n') || bytes.len() > MAX_FRAME {
                return Err(E::Protocol);
            }
            if bytes.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            let Unique(frame) = serde_json::from_slice(&bytes).map_err(|_| E::Protocol)?;
            return classify(frame).map(Some);
        }
        Err(E::Protocol)
    }

    // The disposition is derived only from the method. Never examine,
    // execute or echo the proposed action, paths, credentials or command.
    async fn deny(
        &mut self,
        request: &Value,
        trace: Option<&crate::db::conversation_context::raw::Trace>,
    ) -> Result<(), E> {
        let id = &request["id"];
        let method = token(&request["method"])?;
        let result = match method {
            "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
                json!({"decision":"decline"})
            }
            "item/permissions/requestApproval" => json!({"permissions":{},"scope":"turn"}),
            "item/tool/call" => json!({
                "contentItems":[{"type":"inputText","text":"This tool is unavailable. Call sakti_codemode to use the tools available for this turn."}],
                "success":false
            }),
            "mcpServer/elicitation/request" => {
                json!({"action":"decline","content":null,"_meta":null})
            }
            "execCommandApproval" | "applyPatchApproval" => json!({"decision":"abort"}),
            _ => {
                return self
                    .send(&json!({
                        "id": id, "error":{"code":-32601,"message":"Unsupported request"}
                    }))
                    .await;
            }
        };
        let reply = json!({"id":id,"result":result});
        self.send(&reply).await?;
        if let Some(t) = trace {
            t.record(
                "adapter",
                "host_to_runtime",
                "permission",
                method,
                None,
                Some(id),
                &reply,
            );
        }
        Ok(())
    }
}

impl Client {
    pub(super) async fn next(&mut self, io: &mut Wire<'_>) -> Result<Frame, E> {
        self.next_timeout(io, Duration::from_secs(50), false).await
    }

    pub(super) async fn next_in_turn(&mut self, io: &mut Wire<'_>) -> Result<Frame, E> {
        let secs = if self.policy.is_codemode() { 630 } else { 50 };
        self.next_timeout(io, Duration::from_secs(secs), true).await
    }

    async fn next_timeout(
        &mut self,
        io: &mut Wire<'_>,
        limit: Duration,
        in_turn: bool,
    ) -> Result<Frame, E> {
        super::super::super::super::toolkits::active_timeout(limit, async {
            loop {
                let frame = io.frame().await?.ok_or(E::Protocol)?;
                let Frame::Request(request) = frame else {
                    return Ok(frame);
                };
                self.reject_request(io, &request, in_turn).await?;
            }
        })
        .await
        .map_err(|_| E::Timeout)?
    }

    async fn reject_request(
        &self,
        io: &mut Wire<'_>,
        request: &Value,
        in_turn: bool,
    ) -> Result<(), E> {
        let p = &request["params"];
        let active = in_turn
            && self
                .trace_turn
                .as_deref()
                .is_some_and(|turn| p["turnId"] == turn)
            && self
                .thread
                .as_deref()
                .is_some_and(|thread| p["threadId"] == thread);
        let trace = self.trace.as_ref().filter(|_| {
            active
                && matches!(
                    request["method"].as_str(),
                    Some(
                        "item/commandExecution/requestApproval"
                            | "item/fileChange/requestApproval"
                            | "item/permissions/requestApproval"
                            | "item/tool/call"
                    )
                )
        });
        if let Some(t) = trace {
            let frame = json!({"id":request["id"],"method":request["method"],"params":{"turnId":p["turnId"],"threadId":p["threadId"],"itemId":p["itemId"],"callId":p["callId"]}});
            t.record(
                "adapter",
                "runtime_to_host",
                "permission",
                "approval request",
                None,
                request.get("id"),
                &frame,
            );
        }
        io.deny(request, trace.map(|t| &**t)).await?;
        // Dynamic tools need a client response before they can do any work.
        if active
            && self.policy.is_codemode()
            && request["method"] == "item/tool/call"
            && token(&p["callId"]).is_ok()
        {
            tracing::warn!(
                event = "runtime_tool_rejected",
                provider = "codex",
                tool = %p["tool"].as_str().map(crate::db::conversation_context::raw::diagnostic_text).unwrap_or_default(),
                turn_id = self.trace_turn.as_deref(),
                "Declined an unavailable dynamic tool"
            );
            return Ok(());
        }
        Err(
            if request["method"] == "account/chatgptAuthTokens/refresh" {
                E::AuthRequired
            } else {
                E::PolicyUnsupported
            },
        )
    }

    pub(super) async fn issue(
        &mut self,
        io: &mut Wire<'_>,
        method: &str,
        params: Value,
    ) -> Result<u64, E> {
        // A dropped/expired call leaves its slot occupied. The only permitted
        // further write is an exact interrupt at shutdown, never another RPC.
        if self.pending.is_some() {
            return Err(E::Protocol);
        }
        self.serial = self.serial.checked_add(1).ok_or(E::Protocol)?;
        self.pending = Some(self.serial);
        let frame = json!({"id":self.serial,"method":method,"params":params});
        io.send(&frame).await?;
        if method == "turn/start"
            && let Some(t) = &self.trace
        {
            t.record(
                "adapter",
                "host_to_runtime",
                "prompt",
                method,
                None,
                frame.get("id"),
                &frame,
            );
            t.tentative();
        }
        Ok(self.serial)
    }

    pub(super) fn reply(&mut self, mut frame: Value, resume: Option<&str>) -> Result<Value, E> {
        let expected = self.pending.take().ok_or(E::Protocol)?;
        if frame["id"].as_u64() != Some(expected) {
            return Err(E::Protocol);
        }
        if let Some(error) = frame.get("error") {
            let code = error["code"].as_i64().ok_or(E::Protocol)?;
            let message = error["message"].as_str().ok_or(E::Protocol)?;
            if let Some(thread) = resume {
                return Err(resume_error(thread, message));
            }
            return Err(match code {
                401 | 403 | -32000 => E::AuthRequired,
                -32601 | -32602 => E::UnsupportedConfiguration,
                _ => E::Protocol,
            });
        }
        if !frame["result"].is_object() {
            return Err(E::Protocol);
        }
        Ok(frame["result"].take())
    }

    // Drain only buffered/arriving data for a bounded interval after a
    // terminal result. No late replies or actions are accepted as success.
    pub(crate) async fn finish(&mut self, io: &mut Wire<'_>) -> Result<(), E> {
        let deadline = tokio::time::Instant::now() + Duration::from_millis(150);
        loop {
            if tokio::time::Instant::now() >= deadline {
                return Ok(());
            }
            match tokio::time::timeout_at(deadline, io.output.fill_buf()).await {
                Err(_) | Ok(Ok([])) => return Ok(()),
                Ok(Err(_)) => return Err(E::Protocol),
                Ok(Ok(_)) => {}
            }
            // Finish a started record even if the quiet period expires.
            match timeout(Duration::from_secs(1), io.frame())
                .await
                .map_err(|_| E::Timeout)??
            {
                None => return Ok(()),
                Some(Frame::Notice(n)) => self.idle(&n)?,
                Some(Frame::Reply(_) | Frame::Request(_)) => return Err(E::Protocol),
            }
        }
    }
}

// Provider text can only refine a conservative diagnostic for a *failed*
// resume. In particular it can never authorize a new thread or unarchive.
fn resume_error(thread: &str, message: &str) -> E {
    let text = message.to_ascii_lowercase();
    let reason = if !text.contains(&thread.to_ascii_lowercase()) {
        "resume_unconfirmed"
    } else if text.contains("archived") {
        "resume_archived"
    } else if text.contains("closing") {
        "resume_closing"
    } else if text.contains("writer") || text.contains("already in use") {
        "resume_active_writer"
    } else if text.contains("not found") || text.contains("no rollout") {
        "resume_history_missing"
    } else {
        "resume_unconfirmed"
    };
    tracing::info!(event = "codex_resume_blocked", reason);
    E::PolicyUnsupported
}
