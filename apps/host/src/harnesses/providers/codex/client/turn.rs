use super::{Client, E, Frame, Wire, token};
use sakti_runtime_contract::RunEvent;
use serde_json::{Value, json};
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

struct Active<'a> {
    thread: &'a str,
    id: Option<String>,
    announced: bool,
    accepted: bool,
    complete: bool,
    text: String,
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

    fn items(&self, turn: &Value, restricted: bool) -> Result<(), E> {
        if let Some(items) = turn.get("items") {
            for item in items.as_array().ok_or(E::Protocol)? {
                check_item(item, restricted)?;
            }
        }
        Ok(())
    }

    fn started(&mut self, turn: &Value, restricted: bool) -> Result<(), E> {
        self.bind(&turn["id"])?;
        if turn["status"] != "inProgress" || !turn["error"].is_null() {
            return Err(E::Protocol);
        }
        self.items(turn, restricted)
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
                self.started(&p["turn"], client.restricted)?;
            }
            "turn/completed" => {
                let turn = &p["turn"];
                self.bind(&turn["id"])?;
                self.items(turn, client.restricted)?;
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
            }
            "item/started" | "item/completed" => check_item(&p["item"], client.restricted)?,
            "item/agentMessage/delta" => {
                token(&p["itemId"])?;
                let fragment = p["delta"].as_str().ok_or(E::Protocol)?;
                if self.text.len().saturating_add(fragment.len()) > 32 * 1024 {
                    return Err(E::ReplyTooLarge);
                }
                self.text.push_str(fragment);
                // Before the start reply, buffer without publishing text.
                if self.accepted
                    && !fragment.is_empty()
                    && let Some(tx) = tx
                {
                    tx.send(RunEvent::TextDelta(fragment.to_owned()))
                        .await
                        .map_err(|_| E::Cancelled)?;
                }
            }
            "item/commandExecution/outputDelta"
            | "item/fileChange/outputDelta"
            | "turn/diff/updated"
            | "turn/plan/updated"
                if client.restricted =>
            {
                return Err(E::PolicyUnsupported);
            }
            _ => {}
        }
        Ok(())
    }
}

fn check_item(item: &Value, restricted: bool) -> Result<(), E> {
    if restricted && !allowed_item_type(item) {
        return Err(E::PolicyUnsupported);
    }
    token(&item["type"])?;
    token(&item["id"])?;
    Ok(())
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
            text: String::new(),
        };
        loop {
            match self.next(io).await? {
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
                    active.started(&result["turn"], self.restricted)?;
                    active.accepted = true;
                    if let Some(tx) = tx
                        && !active.text.is_empty()
                    {
                        tx.send(RunEvent::TextDelta(active.text.clone()))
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
                        && let Some(usage) = codex_usage(&params["tokenUsage"])
                    {
                        self.usage = Some(usage);
                    }
                }
                Frame::Request(_) => return Err(E::Protocol),
            }
            if active.complete && active.accepted {
                *cancel = None;
                if self.restricted && active.text.trim().is_empty() {
                    return Err(E::Protocol);
                }
                // Account telemetry is not principal evidence. Confirm the
                // pinned owner again before any authoritative completion.
                self.account(io).await?;
                self.finish(io).await?;
                return Ok(active.text);
            }
        }
    }
}
