use super::super::super::super::toolkits::Grant;
use super::{Client, E, Frame, Policy, Wire, token};
use crate::harnesses::turn::emit_retry;
use sakti_protocol::{CodemodeWsEvent, RetryOwner};
use sakti_runtime_contract::RunEvent;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::mpsc;

pub(super) fn failure(error: &Value) -> E {
    let info = &error["codexErrorInfo"];
    if matches!(info.as_str(), Some("unauthorized" | "authenticationFailed"))
        || matches!(
            info["httpConnectionFailed"]["httpStatusCode"].as_u64(),
            Some(401 | 403)
        )
    {
        E::AuthRequired
    } else if matches!(info.as_str(), Some("modelCap" | "badRequest")) {
        E::UnsupportedConfiguration
    } else {
        E::ProviderFailed
    }
}

pub(crate) fn allowed_item_type(item: &Value) -> bool {
    matches!(
        item["type"].as_str(),
        Some("userMessage" | "agentMessage" | "reasoning")
    )
}

pub(super) fn retry_counts(message: &str, previous: u32) -> (u32, Option<u32>) {
    let fraction = message.split_once('/').and_then(|(left, right)| {
        let attempt: u32 = left
            .trim_end()
            .rsplit(|c: char| !c.is_ascii_digit())
            .next()?
            .parse()
            .ok()?;
        let limit: u32 = right
            .trim_start()
            .split(|c: char| !c.is_ascii_digit())
            .next()?
            .parse()
            .ok()?;
        (attempt > 0 && attempt <= limit).then_some((attempt, Some(limit)))
    });
    fraction.unwrap_or((previous.saturating_add(1), None))
}

struct Active<'a> {
    thread: &'a str,
    id: Option<String>,
    announced: bool,
    accepted: bool,
    complete: bool,
    saw_codemode_tool: bool,
    text: String,
    // The last completed agent message, which Codex reports whole. Narration that
    // precedes a tool call is a separate item and never the final report.
    final_message: Option<String>,
    summary_bytes: usize,
    continuity: bool,
    compaction: Option<String>,
    retry: u32,
}

impl Active<'_> {
    fn bind(&mut self, id: &Value) -> Result<(), E> {
        let id = token(id)?;
        if self.id.as_deref().is_some_and(|known| known != id) {
            return Err(E::Protocol);
        }
        self.id = Some(id.to_owned());
        Ok(())
    }

    fn check(&mut self, item: &Value, policy: Policy, completed: bool) -> Result<bool, E> {
        // A completed tool call after an agent message supersedes that message as
        // narration, so it can never stand as the turn's final report.
        if completed
            && matches!(
                item["type"].as_str(),
                Some(
                    "commandExecution"
                        | "fileChange"
                        | "webSearch"
                        | "mcpToolCall"
                        | "dynamicToolCall"
                )
            )
        {
            self.final_message = None;
        }
        if policy.is_codemode() && item["type"] == "dynamicToolCall" {
            token(&item["id"])?;
            // No dynamic tools are registered. This item describes the request
            // we decline over JSON-RPC, or the runtime's own negative result.
            return match (completed, item["status"].as_str(), &item["success"]) {
                (false, Some("inProgress"), Value::Null)
                | (true, Some("failed"), Value::Bool(false)) => Ok(false),
                _ => Err(E::PolicyUnsupported),
            };
        }
        if policy.is_codemode()
            && item["type"] == "mcpToolCall"
            && item["server"] == "sakti"
            && item["tool"] != "sakti_codemode"
        {
            token(&item["id"])?;
            token(&item["tool"])?;
            // The scoped Sakti MCP bridge denies names outside its grant.
            return match (completed, item["status"].as_str()) {
                (false, Some("inProgress")) | (true, Some("failed")) => Ok(false),
                _ => Err(E::PolicyUnsupported),
            };
        }
        if self.continuity && item["type"] == "contextCompaction" {
            let id = token(&item["id"])?;
            // A completed metadata item is not a tool and grants no authority.
            if completed {
                let turn = self.id.as_deref().ok_or(E::Protocol)?;
                use sha2::{Digest, Sha256};
                self.compaction = Some(format!(
                    "{:x}",
                    Sha256::digest(
                        serde_json::to_vec(&(self.thread, turn, id)).map_err(|_| E::Protocol)?
                    )
                ));
            }
            return Ok(false);
        }
        // A completed agent message is whole in the provider's own framing, so the
        // last one is the visible final message and earlier ones are narration.
        if completed
            && item["type"] == "agentMessage"
            && let Some(text) = item["text"].as_str()
            && !text.trim().is_empty()
        {
            self.final_message = Some(text.to_owned());
        }
        check_item(item, policy)
    }

    fn items(&mut self, turn: &Value, policy: Policy) -> Result<(), E> {
        if let Some(items) = turn.get("items") {
            for item in items.as_array().ok_or(E::Protocol)? {
                let tool = self.check(item, policy, turn["status"] == "completed")?;
                self.saw_codemode_tool |= tool;
            }
        }
        Ok(())
    }

    fn started(&mut self, turn: &Value, policy: Policy) -> Result<(), E> {
        self.bind(&turn["id"])?;
        if turn["status"] != "inProgress" || !turn["error"].is_null() {
            return Err(E::Protocol);
        }
        self.items(turn, policy)
    }

    async fn notice(
        &mut self,
        client: &Client,
        msg: &Value,
        tx: Option<&mpsc::Sender<RunEvent>>,
    ) -> Result<(), E> {
        let p = &msg["params"];
        let method = token(&msg["method"])?;
        let lifecycle = matches!(method, "turn/started" | "turn/completed");
        let item = matches!(
            method,
            "item/started"
                | "item/completed"
                | "item/agentMessage/delta"
                | "item/reasoning/textDelta"
                | "item/reasoning/summaryTextDelta"
                | "item/reasoning/summaryPartAdded"
                | "item/commandExecution/outputDelta"
                | "item/fileChange/outputDelta"
                | "turn/diff/updated"
                | "turn/plan/updated"
        );
        if !lifecycle && !item && method != "error" {
            return client.idle(msg);
        }
        if self.complete
            || token(&p["threadId"])? != self.thread
            || p["turn"]
                .get("threadId")
                .is_some_and(|id| id != self.thread)
        {
            return Err(E::Protocol);
        }
        if !lifecycle || p.get("turnId").is_some() {
            self.bind(&p["turnId"])?;
        }
        match method {
            "turn/started" => {
                if self.announced {
                    return Err(E::Protocol);
                }
                self.announced = true;
                self.started(&p["turn"], client.policy)?;
            }
            "turn/completed" => {
                let turn = &p["turn"];
                self.bind(&turn["id"])?;
                self.items(turn, client.policy)?;
                if let Some(t) = &client.trace
                    && matches!(
                        turn["status"].as_str(),
                        Some("completed" | "failed" | "interrupted")
                    )
                    && (turn["error"].is_null() || failure(&turn["error"]) != E::AuthRequired)
                {
                    let v = json!({"method":method,"params":{"threadId":p["threadId"],"turn":{"id":turn["id"],"status":turn["status"]}}});
                    t.record(
                        "adapter",
                        "runtime_to_host",
                        "turn_end",
                        method,
                        None,
                        None,
                        &v,
                    );
                }
                match turn["status"].as_str() {
                    Some("completed") if turn["error"].is_null() => self.complete = true,
                    Some("failed") if turn["error"].is_null() || turn["error"].is_object() => {
                        return Err(failure(&turn["error"]));
                    }
                    Some("interrupted") => return Err(E::Cancelled),
                    _ => return Err(E::Protocol),
                }
            }
            "error" => {
                let error = &p["error"];
                if !error.is_object() || !error["message"].is_string() {
                    return Err(E::Protocol);
                }
                let code = failure(error);
                if p["willRetry"] != true || code != E::ProviderFailed {
                    return Err(code);
                }
                let (attempt, limit) =
                    retry_counts(error["message"].as_str().unwrap_or_default(), self.retry);
                self.retry = attempt;
                tracing::info!(
                    event = "provider_retry_waiting",
                    provider = "codex",
                    attempt,
                    limit,
                    turn_id = self.id.as_deref()
                );
                emit_retry(CodemodeWsEvent::RetryWaiting {
                    owner: RetryOwner::Provider,
                    attempt,
                    limit,
                    delay_ms: None,
                });
            }
            "item/started" | "item/completed" => {
                let item = &p["item"];
                if let Some(t) = &client.trace
                    && let Some(tag) = item["type"].as_str()
                {
                    let mut meta = json!({"type":tag,"id":item["id"]});
                    let kind = match tag {
                        "agentMessage" => {
                            if let Some(text) = item["text"].as_str() {
                                meta["text"] = json!(text);
                            }
                            Some("runtime_event")
                        }
                        "commandExecution" | "fileChange" | "webSearch" | "mcpToolCall"
                        | "dynamicToolCall"
                            if !(item["server"] == "sakti" && item["tool"] == "sakti_codemode") =>
                        {
                            // Only metadata from native actions. No command/env, embedded MCP config or filesystem internals.
                            for k in ["server", "tool", "status"] {
                                if let Some(s) = item[k].as_str() {
                                    meta[k] = json!(s);
                                }
                            }
                            Some(if method == "item/started" {
                                "tool_call"
                            } else {
                                "tool_result"
                            })
                        }
                        _ => None,
                    };
                    if let Some(kind) = kind {
                        let v = json!({"method":method,"params":{"threadId":p["threadId"],"turnId":p["turnId"],"item":meta}});
                        t.record(
                            "adapter",
                            "runtime_to_host",
                            kind,
                            method,
                            None,
                            item.get("id"),
                            &v,
                        );
                    }
                }
                let tool = self.check(item, client.policy, method == "item/completed")?;
                self.saw_codemode_tool |= tool;
            }
            "item/agentMessage/delta" => {
                token(&p["itemId"])?;
                let fragment = p["delta"].as_str().ok_or(E::Protocol)?;
                if self.text.len().saturating_add(fragment.len()) > 32 * 1024 {
                    return Err(E::ReplyTooLarge);
                }
                if let Some(t) = &client.trace {
                    let v = json!({"method":method,"params":{"threadId":p["threadId"],"turnId":p["turnId"],"itemId":p["itemId"],"delta":fragment}});
                    t.record(
                        "adapter",
                        "runtime_to_host",
                        "assistant_delta",
                        method,
                        None,
                        None,
                        &v,
                    );
                }
                self.text.push_str(fragment);
                if !fragment.is_empty() && self.retry != 0 {
                    self.retry = 0;
                    emit_retry(CodemodeWsEvent::RetryFinished);
                }
                // Before the start reply, buffer without publishing text.
                if self.accepted
                    && !fragment.is_empty()
                    && let Some(tx) = tx
                {
                    crate::harnesses::turn::emit_text(tx, fragment.to_owned())
                        .await
                        .map_err(|_| E::Cancelled)?;
                }
            }
            "item/reasoning/summaryTextDelta" if self.accepted => {
                // Codex publishes this separately from item/reasoning/textDelta.
                // Only the displayable summary belongs in the transcript.
                if token(&p["itemId"]).is_ok()
                    && p["summaryIndex"].as_u64().is_some()
                    && let Some(delta) = p["delta"].as_str().filter(|delta| !delta.is_empty())
                    && self.summary_bytes.saturating_add(delta.len()) <= 8192
                {
                    self.summary_bytes += delta.len();
                    crate::harnesses::turn::emit_thought_summary(delta);
                }
            }
            "item/commandExecution/outputDelta"
            | "item/fileChange/outputDelta"
            | "turn/diff/updated"
            | "turn/plan/updated"
                if client.policy.is_strict() =>
            {
                return Err(E::PolicyUnsupported);
            }
            _ => {}
        }
        Ok(())
    }
}

fn check_item(item: &Value, policy: Policy) -> Result<bool, E> {
    match policy {
        Policy::Unrestricted => {}
        Policy::Restricted => {
            if !allowed_item_type(item) {
                return Err(E::PolicyUnsupported);
            }
        }
        Policy::Codemode { allow_web_search } => {
            if !super::admit_codemode_item(item, allow_web_search) {
                return Err(E::PolicyUnsupported);
            }
        }
    }
    token(&item["type"])?;
    token(&item["id"])?;
    Ok(item["type"] == "mcpToolCall"
        && item["server"] == "sakti"
        && item["tool"] == "sakti_codemode")
}

fn codex_usage(value: &Value) -> Option<Value> {
    use crate::db::conversation_context::counters;
    const FIELDS: &[&str] = &[
        "inputTokens",
        "cachedInputTokens",
        "outputTokens",
        "reasoningOutputTokens",
        "totalTokens",
    ];
    let last = counters(&value["last"], FIELDS);
    let total = counters(&value["total"], FIELDS);
    let window = value["modelContextWindow"]
        .as_u64()
        .filter(|&size| size != 0);
    (last.is_some() || total.is_some() || window.is_some()).then(|| {
        json!({
            "source": "codex", "last": last, "total": total, "context_limit": window,
        })
    })
}

impl Client {
    // Called once, only after the adapter's final dispatch barrier. A lost
    // reply never leads to another turn/start, even if a completion raced it.
    pub(crate) async fn turn(
        &mut self,
        io: &mut Wire<'_>,
        params: Value,
        cancel: &mut Option<Value>,
        tx: Option<&mpsc::Sender<RunEvent>>,
        sent: impl FnOnce() + Send,
    ) -> Result<String, E> {
        self.turn_inner(io, params, cancel, tx, sent, None).await
    }

    pub(in super::super) async fn turn_codemode(
        &mut self,
        io: &mut Wire<'_>,
        params: Value,
        cancel: &mut Option<Value>,
        tx: Option<&mpsc::Sender<RunEvent>>,
        sent: impl FnOnce() + Send,
        grant: &Arc<Grant>,
    ) -> Result<String, E> {
        self.turn_inner(io, params, cancel, tx, sent, Some(grant))
            .await
    }

    async fn turn_inner(
        &mut self,
        io: &mut Wire<'_>,
        params: Value,
        cancel: &mut Option<Value>,
        tx: Option<&mpsc::Sender<RunEvent>>,
        sent: impl FnOnce() + Send,
        accepted_grant: Option<&Arc<Grant>>,
    ) -> Result<String, E> {
        let thread = self.thread.clone().ok_or(E::Protocol)?;
        if params["threadId"] != thread || !self.authenticated {
            return Err(E::Protocol);
        }
        self.usage = None;
        let id = self.issue(io, "turn/start", params).await?;
        sent();
        let mut active = Active {
            thread: &thread,
            id: None,
            announced: false,
            accepted: false,
            complete: false,
            saw_codemode_tool: false,
            text: String::new(),
            final_message: None,
            summary_bytes: 0,
            continuity: self.continuity,
            compaction: None,
            retry: 0,
        };
        loop {
            match self.next_in_turn(io).await? {
                Frame::Reply(frame) => {
                    let result = self.reply(frame, None)?;
                    if result
                        .get("threadId")
                        .is_some_and(|id| id != thread.as_str())
                        || result["turn"]
                            .get("threadId")
                            .is_some_and(|id| id != thread.as_str())
                    {
                        return Err(E::Protocol);
                    }
                    active.started(&result["turn"], self.policy)?;
                    active.accepted = true;
                    self.trace_turn = active.id.clone();
                    if let Some(t) = &self.trace {
                        t.accepted();
                    }
                    // Receipt follows actual provider turn/start acceptance, never
                    // mere preparation, inventory success, or a failed send.
                    if let Some(grant) = accepted_grant {
                        grant
                            .accepted_notifications()
                            .await
                            .map_err(|_| E::Protocol)?;
                    }
                    if let Some(tx) = tx
                        && !active.text.is_empty()
                    {
                        crate::harnesses::turn::emit_text(tx, active.text.clone())
                            .await
                            .map_err(|_| E::Cancelled)?;
                    }
                    *cancel = Some(json!({"id":id+1,"method":"turn/interrupt",
                        "params":{"threadId":thread,"turnId":active.id}}));
                }
                Frame::Notice(n) => {
                    active.notice(self, &n, tx).await?;
                    let params = &n["params"];
                    if n["method"] == "thread/tokenUsage/updated"
                        && active
                            .id
                            .as_deref()
                            .is_some_and(|id| params["turnId"] == id)
                    {
                        self.usage = codex_usage(&params["tokenUsage"]);
                    }
                }
                Frame::Request(_) => return Err(E::Protocol),
            }
            if active.complete && active.accepted {
                *cancel = None;
                let empty_invalid = match self.policy {
                    Policy::Unrestricted => false,
                    Policy::Restricted => active.text.trim().is_empty(),
                    Policy::Codemode { .. } => {
                        active.text.trim().is_empty() && !active.saw_codemode_tool
                    }
                };
                if empty_invalid {
                    return Err(E::Protocol);
                }
                // Account telemetry is not principal evidence. Confirm the
                // pinned owner again before any authoritative completion.
                self.trace_turn = None;
                self.account(io).await?;
                self.finish(io).await?;
                if self.continuity {
                    self.compaction_id = active.compaction;
                    self.completed_turn = active.id;
                }
                // Publish the boundary evidence only for the turn that actually
                // completed, so a later failure cannot claim a final report.
                if let Some(grant) = accepted_grant
                    && let Some(text) = active.final_message.take()
                    && let Some((_, plan)) = grant.native_plan()
                {
                    let _ = plan.final_message.set(text);
                }
                return Ok(active.text);
            }
        }
    }
}
