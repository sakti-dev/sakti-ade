//! Pinned Pi 0.99 JSONL: a prompt response is preflight, not completion.
//! One outstanding command; no steering, retry, implicit restore or bash RPC.
use super::{
    codedb::{self, Tools},
    launch::{self, Launch},
};
use crate::worker_execution::{
    WorkerEvent, WorkerRun,
    activity::{Event as Activity, relative_path},
    native_resume::{Negotiation, Request, Response, evidence, pi as resume},
};
use crate::{harnesses::pi_wire, lifecycle_contract::PermissionMode};
use sakti_protocol::ToolKind;
use sakti_runtime_contract::RunErrorCode as E;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout},
    sync::{mpsc, oneshot},
    time::timeout,
};

const BAD: E = E::Protocol;
const LARGE: E = E::ReplyTooLarge;
const CONFIG: E = E::UnsupportedConfiguration;

pub(super) struct Rpc {
    pub input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    budget: pi_wire::Budget,
    pub uncertain: bool,
    native: bool,
    store: Option<PathBuf>,
    prior: usize,
    tools: Tools,
    codedb: bool,
    pub(super) usage: Option<Value>,
    context_limit: Option<u64>,
}

#[derive(PartialEq)]
pub(super) struct State {
    pub session: String,
    provider: String,
    id: String,
    thinking: String,
}

impl State {
    pub(super) fn model(&self) -> String {
        format!("{}/{}", self.provider, self.id)
    }

    pub(super) fn policy(&self, run: &WorkerRun) -> Result<[u8; 32], E> {
        let model = format!("{}/{}", self.provider, self.id);
        let policy = evidence::policy(run, &model, Some(&self.thinking)).ok_or(CONFIG)?;
        Ok(codedb::policy(run, policy))
    }
}

fn string(v: &Value) -> Result<&str, E> {
    v.as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256)
        .ok_or(BAD)
}

impl Rpc {
    pub fn new(input: ChildStdin, output: ChildStdout, native: bool) -> Self {
        Self {
            input: Some(input),
            output: BufReader::new(output),
            budget: pi_wire::Budget::default(),
            uncertain: false,
            native,
            store: None,
            prior: 0,
            tools: Tools::default(),
            codedb: false,
            usage: None,
            context_limit: None,
        }
    }

    async fn frame(&mut self) -> Result<Value, E> {
        loop {
            let v = self.raw_frame().await?;
            // The Host hook connects only during the authorized prompt. Keep the
            // original strict unsolicited-output checks at every earlier fence.
            if !self.codedb || !codedb::diagnostic(&v) {
                return Ok(v);
            }
        }
    }

    async fn raw_frame(&mut self) -> Result<Value, E> {
        let line = self.budget.read(&mut self.output).await?;
        let v = if self.native || self.codedb {
            serde_json::from_slice::<evidence::Unique>(&line)
                .map_err(|_| BAD)?
                .0
        } else {
            serde_json::from_slice(&line).map_err(|_| BAD)?
        };
        if !v.is_object() || !v["type"].is_string() {
            return Err(BAD);
        }
        Ok(v)
    }

    async fn call(&mut self, command: &str, mut body: Value) -> Result<Value, E> {
        let id = uuid::Uuid::new_v4().to_string();
        body["type"] = json!(command);
        body["id"] = json!(id);
        pi_wire::send(self.input.as_mut().ok_or(BAD)?, &body).await?;
        #[cfg(test)]
        if command == "prompt" {
            crate::worker_execution::conformance::sent();
        }
        let mut v = self.frame().await?;
        if v["type"] != "response" {
            // Unsolicited work before a prompt cannot be called safe to retry.
            self.uncertain = true;
            return Err(BAD);
        }
        if v["id"] != id || v["command"] != command {
            self.uncertain |= v["command"] == "prompt";
            return Err(BAD);
        }
        if v["success"] != true || v.get("error").is_some() {
            return Err(pi_wire::error(&v["error"]));
        }
        Ok(v["data"].take())
    }

    async fn state(&mut self, count: usize) -> Result<State, E> {
        let s = self.call("get_state", json!({})).await?;
        if s["isStreaming"] != false
            || s["isCompacting"] != false
            || s["pendingMessageCount"] != 0
            || s["messageCount"] != count
            || match &self.store {
                Some(dir) => !resume::idle(&s, dir, string(&s["sessionId"])?),
                None => !s["sessionFile"].is_null(),
            }
        {
            self.uncertain = true;
            return Err(BAD);
        }
        if s["autoCompactionEnabled"] != false {
            return Err(E::PolicyUnsupported);
        }
        let thinking = string(&s["thinkingLevel"])?;
        if !launch::level(thinking) {
            return Err(CONFIG);
        }
        self.context_limit = s["model"]["contextWindow"].as_u64();
        Ok(State {
            session: string(&s["sessionId"])?.to_owned(),
            provider: string(&s["model"]["provider"])?.to_owned(),
            id: string(&s["model"]["id"])?.to_owned(),
            thinking: thinking.to_owned(),
        })
    }

    pub async fn configure(&mut self, run: &WorkerRun) -> Result<State, E> {
        for command in ["set_auto_retry", "set_auto_compaction"] {
            self.call(command, json!({"enabled":false})).await?;
        }
        let available = self.call("get_available_models", json!({})).await?;
        let models = available["models"].as_array().ok_or(BAD)?;
        if models.is_empty() {
            return Err(E::AuthRequired);
        }
        let config = &run.selection.configuration;
        let mut state = self.state(self.prior).await?;
        if let Some((provider, id)) = config.model.as_deref().and_then(launch::model)
            && (provider != state.provider || id != state.id)
        {
            if !models
                .iter()
                .any(|m| m["provider"] == provider && m["id"] == id)
            {
                return Err(CONFIG);
            }
            self.call("set_model", json!({"provider":provider,"modelId":id}))
                .await?;
            state = self.state(self.prior).await?;
        }
        if let Some(level) = config.options.get("thought_level")
            && level != &state.thinking
        {
            self.call("set_thinking_level", json!({"level":level}))
                .await?;
            state = self.state(self.prior).await?;
        }
        let effective = (state.provider.as_str(), state.id.as_str());
        if launch::model(&format!("{}/{}", state.provider, state.id)) != Some(effective)
            || config
                .model
                .as_deref()
                .is_some_and(|m| launch::model(m) != Some(effective))
            || config
                .options
                .get("thought_level")
                .is_some_and(|t| *t != state.thinking)
            || models
                .iter()
                .filter(|m| m["provider"] == state.provider && m["id"] == state.id)
                .count()
                != 1
        {
            return Err(CONFIG);
        }
        Ok(state)
    }

    pub async fn gate(
        &mut self,
        events: &mpsc::Sender<WorkerEvent>,
        pid: Option<u32>,
    ) -> Result<(), E> {
        let (tx, rx) = oneshot::channel();
        let event = match pid {
            Some(pid) => WorkerEvent::Launched(pid, tx),
            None => WorkerEvent::Dispatch(tx),
        };
        self.ack(events, event, rx).await
    }

    pub(super) async fn negotiate(
        &mut self,
        events: &mpsc::Sender<WorkerEvent>,
        run: &WorkerRun,
        request: Request,
    ) -> Result<Response, E> {
        let (ack, response) = oneshot::channel();
        let event = WorkerEvent::Native(Negotiation {
            operation: run.operation_id.clone(),
            request,
            ack,
        });
        self.ack(events, event, response).await
    }

    async fn ack<T>(
        &mut self,
        events: &mpsc::Sender<WorkerEvent>,
        event: WorkerEvent,
        rx: oneshot::Receiver<T>,
    ) -> Result<T, E> {
        // Any bytes between commands (including while a durable ack is
        // outstanding) are not attributable to our future prompt.
        tokio::select! {
            biased;
            data = self.output.fill_buf() => {
                self.uncertain |= data.is_ok_and(|b| !b.is_empty());
                Err(BAD)
            }
            result = async {
                events.send(event).await.map_err(|_| E::Cancelled)?;
                rx.await.map_err(|_| E::Cancelled)
            } => result,
        }
    }

    pub(super) async fn switch(
        &mut self,
        run: &WorkerRun,
        dir: &Path,
        restore: Option<&str>,
    ) -> Result<State, E> {
        use std::{fs, os::unix::fs::OpenOptionsExt};
        // 0.99.0 _setSessionFile initializes a zero-length file in place.
        // Never point it at an absent old session: doing so silently creates
        // an unrelated session. O_EXCL is permitted only after Open (first)
        // or a durable Replacement grant. Pi owns the ID/header format.
        self.prior = if let Some(id) = restore {
            evidence::pi_messages(run, dir, id)
                .filter(|count| *count > 0)
                .ok_or(BAD)?
        } else {
            if !evidence::empty(run, dir) {
                return Err(BAD);
            }
            fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(dir.join("session"))
                .map_err(|_| BAD)?;
            0
        };
        if self.prior > 0 && run.permission_mode == PermissionMode::FullAccess {
            let store = dir.to_owned();
            self.tools = tokio::task::spawn_blocking(move || Tools::prior(&store))
                .await
                .map_err(|_| BAD)??;
        }
        let frame = resume::restore(run, dir).ok_or(BAD)?;
        let result = self.call("switch_session", frame).await?;
        if result["cancelled"] != false {
            return Err(BAD);
        }
        self.store = Some(dir.to_owned());
        let state = self.configure(run).await?;
        if restore.is_some_and(|id| id != state.session)
            || evidence::pi_messages(run, dir, &state.session) != Some(self.prior)
        {
            return Err(BAD);
        }
        Ok(state)
    }

    async fn event(&mut self, expected: &str) -> Result<Value, E> {
        let v = self.frame().await?;
        if v["type"] != expected || v.get("id").is_some() {
            return Err(BAD);
        }
        Ok(v)
    }

    async fn input_messages(
        &mut self,
        launch: &Launch,
        session: &str,
        prompt: &str,
    ) -> Result<usize, E> {
        let mut user = self.event("message_start").await?["message"].take();
        let mut count = 1;
        if user["role"] == "system" {
            self.tools.apply(&user)?;
            if self.event("message_end").await?["message"] != user {
                return Err(E::PolicyUnsupported);
            }
            user = self.event("message_start").await?["message"].take();
            count += 1;
        }
        launch.check_tools(session, &self.tools)?;
        let content = &user["content"];
        if user["role"] != "user"
            || !(content == prompt || content == &json!([{"type":"text","text":prompt}]))
            || self.event("message_end").await?["message"] != user
        {
            return Err(BAD);
        }
        Ok(count)
    }

    async fn assistant(&mut self, state: &State) -> Result<Value, E> {
        let start = self.event("message_start").await?["message"].take();
        if start["role"] != "assistant" {
            return Err(BAD);
        }
        let mut streamed = 0;
        loop {
            let mut v = self.frame().await?;
            if v.get("id").is_some() {
                return Err(BAD);
            }
            if v["type"] == "message_end" {
                let msg = v["message"].take();
                if msg["role"] != "assistant"
                    || msg["provider"] != state.provider
                    || msg["model"] != state.id
                {
                    return Err(BAD);
                }
                return match msg["stopReason"].as_str() {
                    Some("stop" | "toolUse") => Ok(msg),
                    Some("error") => Err(pi_wire::error(&msg["errorMessage"])),
                    Some("aborted") => Err(E::Cancelled),
                    _ => Err(BAD),
                };
            }
            let update = &v["assistantMessageEvent"];
            if v["type"] != "message_update" || !update["contentIndex"].is_u64() {
                return Err(BAD);
            }
            // message_end is authoritative. Never relay reasoning, tool
            // payloads, partial output, usage, diagnostics or extension events.
            match update["type"].as_str() {
                Some("text_delta") => {
                    streamed += update["delta"].as_str().ok_or(BAD)?.len();
                    if streamed > 32768 {
                        return Err(LARGE);
                    }
                }
                Some("thinking_delta" | "toolcall_delta") if update["delta"].is_string() => {}
                Some(
                    "text_start" | "text_end" | "thinking_start" | "thinking_end"
                    | "toolcall_start" | "toolcall_end",
                ) => {}
                _ => return Err(BAD),
            }
        }
    }

    async fn tools(
        &mut self,
        calls: BTreeMap<String, Value>,
        events: &mpsc::Sender<WorkerEvent>,
        launch: &Launch,
        cwd: &Path,
        ordinal: &mut u32,
    ) -> Result<Vec<Value>, E> {
        // Parallel execution may interleave notifications from different IDs.
        let mut pending = calls;
        let mut active = BTreeMap::new();
        let mut results = Vec::new();
        // Pi may finish parallel executions out of order, then emit result
        // messages in call order. Keep all three per-ID transitions mandatory.
        let mut finished = BTreeMap::new();
        while !pending.is_empty() || !active.is_empty() || !finished.is_empty() {
            let v = self.frame().await?;
            if v.get("id").is_some() {
                return Err(BAD);
            }
            if v["type"] == "message_start" {
                let result = &v["message"];
                let id = string(&result["toolCallId"])?;
                let (name, error) = finished.remove(id).ok_or(BAD)?;
                if result["role"] != "toolResult"
                    || result["toolName"] != name
                    || result["isError"] != error
                    || &self.event("message_end").await?["message"] != result
                {
                    return Err(BAD);
                }
                results.push(result.clone());
                continue;
            }
            let id = string(&v["toolCallId"])?;
            match v["type"].as_str() {
                Some("tool_execution_start") => {
                    let call = pending.remove(id).ok_or(BAD)?;
                    if v["toolName"] != call["name"] || v["args"] != call["arguments"] {
                        return Err(BAD);
                    }
                    *ordinal += 1;
                    let kind = match v["toolName"].as_str() {
                        Some("read") => ToolKind::Read,
                        Some("edit") => ToolKind::Edit,
                        Some("write") => ToolKind::Write,
                        Some("find" | "grep" | "ls") => ToolKind::Search,
                        Some("bash") => ToolKind::Command,
                        _ => ToolKind::Other,
                    };
                    let path = if matches!(kind, ToolKind::Read | ToolKind::Edit | ToolKind::Write)
                    {
                        v["args"]["path"]
                            .as_str()
                            .and_then(|path| relative_path(path, cwd))
                            .filter(|path| launch.public(path))
                    } else {
                        None
                    };
                    events
                        .send(WorkerEvent::Activity(Activity::Start {
                            ordinal: *ordinal,
                            kind,
                            path,
                        }))
                        .await
                        .map_err(|_| E::Cancelled)?;
                    active.insert(id.to_owned(), (call, *ordinal));
                }
                Some("tool_execution_update") => {
                    if active.get(id).ok_or(BAD)?.0["name"] != v["toolName"] {
                        return Err(BAD);
                    }
                }
                Some("tool_execution_end") => {
                    let (call, ordinal) = active.remove(id).ok_or(BAD)?;
                    if call["name"] != v["toolName"] || !v["isError"].is_boolean() {
                        return Err(BAD);
                    }
                    events
                        .send(WorkerEvent::Activity(Activity::End {
                            ordinal,
                            failed: v["isError"].as_bool().ok_or(BAD)?,
                        }))
                        .await
                        .map_err(|_| E::Cancelled)?;
                    finished.insert(id.to_owned(), (v["toolName"].clone(), v["isError"].clone()));
                }
                _ => return Err(BAD),
            }
        }
        Ok(results)
    }

    pub async fn turn(
        &mut self,
        launch: &Launch,
        state: State,
        prompt: &str,
        events: &mpsc::Sender<WorkerEvent>,
        cwd: &Path,
    ) -> Result<String, E> {
        // Set before starting a potentially partial write. A failed preflight
        // response after this point is not evidence that replay is safe.
        self.uncertain = true;
        self.codedb = launch.has_codedb();
        let reply = self.call("prompt", json!({"message":prompt})).await?;
        if reply["disposition"] != "started" {
            return Err(BAD);
        }
        self.event("agent_start").await?;
        let mut count = 0;
        let mut text = String::new();
        let mut seen = std::collections::BTreeSet::new();
        let mut ordinal = 0;
        loop {
            self.event("turn_start").await?;
            if count == 0 {
                count = self.input_messages(launch, &state.session, prompt).await?;
            }
            let msg = self.assistant(&state).await?;
            if let Some(usage) = crate::db::conversation_context::pi_usage(&msg, self.context_limit)
            {
                self.usage = Some(usage);
            }
            let mut calls = BTreeMap::new();
            for part in msg["content"].as_array().ok_or(BAD)? {
                match part["type"].as_str() {
                    Some("thinking") => {}
                    Some("text") => {
                        let value = part["text"].as_str().ok_or(BAD)?;
                        if text.len() + value.len() > 32768 {
                            return Err(LARGE);
                        }
                        text.push_str(value);
                    }
                    Some("toolCall")
                        if self.tools.permits(&part["name"]) && part["arguments"].is_object() =>
                    {
                        let id = string(&part["id"])?;
                        if !seen.insert(id.to_owned()) || seen.len() > 512 {
                            return Err(BAD);
                        }
                        calls.insert(id.to_owned(), part.clone());
                    }
                    _ => return Err(BAD),
                }
            }
            if (msg["stopReason"] == "stop") != calls.is_empty() {
                return Err(BAD);
            }
            let results = self.tools(calls, events, launch, cwd, &mut ordinal).await?;
            count += 1 + results.len();
            let end = self.event("turn_end").await?;
            if end["message"] != msg || end["toolResults"].as_array() != Some(&results) {
                return Err(BAD);
            }
            if results.is_empty() {
                let done = self.event("agent_end").await?;
                let messages = done["messages"].as_array().ok_or(BAD)?;
                if done["willRetry"] != false
                    || messages.len() != count
                    || messages.last() != Some(&msg)
                {
                    return Err(BAD);
                }
                break;
            }
        }
        self.event("agent_settled").await?;
        if self.state(self.prior + count).await? != state
            || (self.store.is_some() && text.contains(&state.session))
            || !launch.public(&text)
        {
            return Err(BAD);
        }
        Ok(text)
    }

    pub async fn abort(&mut self) {
        // 0.99 clears queued steering/follow-ups before abort. Do not wait on
        // responses that might be behind a partially read frame. Reap regardless.
        if let Some(input) = &mut self.input {
            let _ = timeout(Duration::from_millis(250), async {
                input.write_all(
                    b"{\"type\":\"clear_queue\",\"id\":\"clear\"}\n{\"type\":\"abort\",\"id\":\"abort\"}\n"
                ).await
            }).await;
        }
    }

    pub async fn close(&mut self) -> Result<(), E> {
        drop(self.input.take());
        if !self.output.fill_buf().await.map_err(|_| BAD)?.is_empty() {
            return Err(BAD);
        }
        Ok(())
    }
}
