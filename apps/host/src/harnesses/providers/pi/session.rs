//! Native Pi RPC for discovery, Captain, and independent Verify.
use super::super::super::{
    process::Tree,
    registry::Record,
    roles, toolkits,
    turn::{self, Input, Ready},
};
use super::{self as pi, config, wire as pi_wire};
use crate::plan::native::{
    InstructionDelivery, NativePlan, PiPreOffer, TurnObservation, UsageSample,
};
use sakti_protocol::{
    AgentAvailability, AgentDescriptor, AgentModel, AgentOption, CodemodeWsEvent, RetryOwner,
};
use sakti_runtime_contract::{
    RunCompletion, RunErrorCode as E, RunFailure, prompts::tools::NO_SAKTI_TOOLS,
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path, sync::Arc, time::Duration};
use tokio::{
    io::BufReader,
    process::{ChildStdin, ChildStdout, Command},
    sync::watch,
    time::timeout,
};

type ProviderKeys = std::collections::BTreeMap<std::ffi::OsString, std::ffi::OsString>;

pub(crate) fn pi_worker_checkpoint(
    host: &crate::harnesses::Harnesses,
    run: &crate::worker_execution::WorkerRun,
) -> Option<crate::worker_execution::native_resume::Verified> {
    use crate::worker_execution::native_resume::{Verified, evidence};
    if run.selection.profile_id.is_some() || !roles::worker_available(host, "pi") {
        return None;
    }
    let record = super::super::super::registry::get("pi")?;
    let executable = roles::candidates(&host.root(), record, Some(roles::Route::Worker))
        .ok()?
        .into_iter()
        .next()?;
    let runtime = roles::runtime(record, &[&executable]).ok()?;
    let settings = &run.selection.configuration;
    let model = settings.model.as_deref()?;
    let level = settings.options.get("thought_level")?;
    let keys = pi::PROVIDER_KEYS
        .iter()
        .filter_map(|&name| std::env::var_os(name).map(|value| (name.into(), value)))
        .collect();
    let selected = configured(Some(model)).ok()?;
    let identity = profile_id(selected.as_ref(), &run.attempt.attempt_id, &keys).ok()?;
    use sha2::{Digest, Sha256};
    Some(Verified {
        install: Sha256::digest(format!("sakti.pi.worker.codemode.v1:{runtime}:{identity}")).into(),
        policy: evidence::pi_codemode_policy(run, model, level)?,
        requires_principal: false,
        first_session_pending: true,
        session: evidence::pi_codemode_session,
        missing: evidence::pi_codemode_missing,
    })
}

fn configured(model: Option<&str>) -> Result<Option<config::Model>, E> {
    Ok(model
        .and_then(config::model)
        .map(|(provider, model)| config::configured(provider, model))
        .transpose()?
        .flatten())
}

fn profile_id(model: Option<&config::Model>, salt: &str, keys: &ProviderKeys) -> Result<String, E> {
    use sha2::{Digest, Sha256};
    if let Some(model) = model {
        return model.identity(salt);
    }
    // Same sorted env subset and domain as the private Pi launch in prepare_role.
    let mut h = Sha256::new();
    h.update(b"sakti.pi.onboarding.ambient.v1");
    h.update(salt.as_bytes());
    for (key, value) in keys {
        h.update(key.as_encoded_bytes());
        let bytes = value.as_encoded_bytes();
        h.update((bytes.len() as u64).to_be_bytes());
        h.update(bytes);
    }
    Ok(format!("{:x}", h.finalize()))
}

// Re-bind the exact private launch profile, not a second invocation of a
// mutable ambient command. Neither key set nor private paths enter receipts.
fn same_profile(
    command: &Command,
    selected: Option<&str>,
    fresh: (&str, &str),
    prior: (&str, &str),
) -> Result<bool, E> {
    if fresh.1 == prior.1 {
        return Ok(fresh.0 == prior.0);
    }
    let model = configured(selected)?;
    let keys = command
        .as_std()
        .get_envs()
        .filter_map(|(key, value)| {
            if pi::PROVIDER_KEYS.iter().any(|name| key == *name) {
                value.map(|v| (key.to_owned(), v.to_owned()))
            } else {
                None
            }
        })
        .collect();
    Ok(profile_id(model.as_ref(), fresh.1, &keys)? == fresh.0
        && profile_id(model.as_ref(), prior.1, &keys)? == prior.0)
}

impl PiPreOffer {
    /// Read local runtime/profile bindings only. No process, provider probe,
    /// session preparation or credential material leaves this check.
    pub(crate) fn validate(&self, root: &Path, model: Option<&str>) -> Result<(), E> {
        self.validate_role(root, model, "onboarding")
    }

    pub(crate) fn validate_role(
        &self,
        root: &Path,
        model: Option<&str>,
        role: &str,
    ) -> Result<(), E> {
        let route = match role {
            "onboarding" => Some(roles::Route::Onboarding),
            "captain" => Some(roles::Route::Plan),
            "leader" => None,
            "verify" => Some(roles::Route::Verify),
            "subagent" => Some(roles::Route::Subagent),
            "assessment" => Some(roles::Route::Assessment),
            _ => return Err(E::PolicyUnsupported),
        };
        let record = super::super::super::registry::get("pi").ok_or(E::Unavailable)?;
        let exe = roles::candidates(root, record, route)?
            .into_iter()
            .next()
            .ok_or(E::Unavailable)?;
        if witness_runtime(role, &roles::runtime(record, &[&exe])?) != self.runtime {
            return Err(E::Unavailable);
        }
        let keys = pi::PROVIDER_KEYS
            .iter()
            .filter_map(|&key| std::env::var_os(key).map(|value| (key.into(), value)))
            .collect();
        if profile_id(configured(model)?.as_ref(), &self.salt, &keys)? != self.profile {
            return Err(E::AuthRequired);
        }
        Ok(())
    }
}

// Wave 1's Onboarding stamp remains valid. New role witnesses are disjoint.
fn witness_runtime(role: &str, stamp: &str) -> String {
    if role == "onboarding" {
        stamp.to_owned()
    } else {
        format!("pi:{role}:v1:{stamp}")
    }
}

fn native_prompt(input: &Value, plan: &NativePlan, resumed: bool) -> Result<(String, bool), E> {
    let [_, completed, current] = input.as_array().map(Vec::as_slice).ok_or(E::Protocol)? else {
        return Err(E::Protocol);
    };
    let user: String = serde_json::from_str(
        current["text"]
            .as_str()
            .and_then(|s| s.strip_prefix("Current user message (JSON string): "))
            .ok_or(E::Protocol)?,
    )
    .map_err(|_| E::Protocol)?;
    let history = completed["text"]
        .as_str()
        .and_then(|s| s.strip_prefix("Completed Host exchanges (JSON): "))
        .ok_or(E::Protocol)?;
    let seed = !resumed && history != "[]";
    let mut prompt = String::new();
    if seed {
        prompt.push_str("Previously completed Host exchanges (JSON): ");
        prompt.push_str(history);
        prompt.push_str("\n\n");
    }
    if let Some(context) = plan.with_turn_update(resumed).filter(|s| !s.is_empty()) {
        if context.len() > 128 * 1024 {
            return Err(E::ReplyTooLarge);
        }
        prompt.push_str("Current turn context (JSON string): ");
        prompt.push_str(&json!(context).to_string());
        prompt.push_str("\n\n");
    }
    if !prompt.is_empty() || user.trim_start().starts_with(['/', '!', '@']) {
        prompt.push_str("Current user message\n");
    }
    prompt.push_str(&user);
    Ok((prompt, seed))
}

fn compacted(event: &Value) -> bool {
    event["type"] == "compaction_end"
        && event["aborted"] == false
        && event["errorMessage"].is_null()
        && event["result"].is_object()
        && event["result"]["firstKeptEntryId"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
}

// Pi checks whether it needs to compact *before* it emits the correlated
// prompt-acceptance response. These progress events are not acceptance and
// must not trigger notification receipts. Never swallow tool/message frames.
fn compaction_progress(frame: &Value, started: &mut bool) -> bool {
    if frame.get("id").is_some() {
        return false;
    }
    match frame["type"].as_str() {
        Some("compaction_start") => {
            *started = true;
            true
        }
        Some("compaction_end") => {
            *started = false;
            true
        }
        Some("summarization_retry_attempt_start") => *started && frame["source"] == "compaction",
        Some("summarization_retry_scheduled" | "summarization_retry_finished") => *started,
        _ => false,
    }
}

fn occupancy(data: &Value, state: &Value, session: &str, stamp: &str) -> Option<UsageSample> {
    let window = data["contextUsage"]["contextWindow"].as_u64()?;
    let occupied_tokens = data["contextUsage"]["tokens"].as_u64()?;
    if data["sessionId"].as_str() != Some(session)
        || state["sessionId"].as_str() != Some(session)
        || window == 0
        || occupied_tokens > window
        || state["model"]["contextWindow"]
            .as_u64()
            .is_some_and(|n| n != window)
    {
        return None;
    }
    use sha2::{Digest, Sha256};
    let measured = json!([
        "pi.context_usage.v1",
        session,
        stamp,
        state["model"]["provider"].as_str()?,
        state["model"]["id"].as_str()?,
        state["thinkingLevel"],
        window
    ]);
    let basis = format!("pi:contextUsage:{:x}", Sha256::digest(measured.to_string()));
    Some(UsageSample {
        basis,
        occupied_tokens,
    })
}

/// Call after private home/socket preparation; no other extensions or native tools.
pub(crate) fn codemode_launch_args(cmd: &mut Command, lifecycle: &Path) -> Result<(), E> {
    if !lifecycle.is_absolute()
        || lifecycle.file_name() != Some(std::ffi::OsStr::new("lifecycle.mjs"))
    {
        return Err(E::PolicyUnsupported);
    }
    cmd.args([
        "--no-builtin-tools",
        "--no-extensions",
        "--no-skills",
        "--no-prompt-templates",
        "--no-themes",
        "--no-context-files",
        "--no-approve",
        "--offline",
        "--extension",
    ])
    .arg(lifecycle)
    .env("SAKTI_PI_CODEMODE_ONLY", "1")
    .env_remove("SAKTI_PI_REVIEW_SCHEMA")
    .env_remove("SAKTI_PI_SUBMISSION_ONLY");
    Ok(())
}

pub(crate) fn admit_codemode_event(event: &Value) -> bool {
    event["toolName"] == "sakti_codemode" && event["parentToolCallId"].is_null()
}

const THINKING: &[&str] = &["off", "minimal", "low", "medium", "high", "xhigh", "max"];

// Pi announces an automatic retry synchronously after the failed attempt settles, so a
// provisionally failed attempt waits this long for `auto_retry_start` before it settles.
const RETRY_SETTLE_PROBE: Duration = Duration::from_secs(2);

struct Rpc {
    trace: Option<crate::db::conversation_context::raw::AdapterTrace>,
    code_only: bool,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    budget: pi_wire::Budget,
    persistent: bool,
    compaction: bool,
    // The runtime accepted `set_auto_retry`. A runtime that rejects it keeps the old
    // immediate terminal outcome instead of waiting for events it never emits.
    retry: bool,
    // True between an announced retry and its terminal outcome, so progress is published
    // once and cleared exactly once, including when Stop interrupts the wait.
    retrying: bool,
}

impl Rpc {
    async fn read(&mut self) -> Result<Value, E> {
        let line = self.budget.read(&mut self.output).await?;
        serde_json::from_slice(&line).map_err(|_| E::Protocol)
    }

    fn finish_retry(&mut self) {
        if std::mem::take(&mut self.retrying) {
            crate::harnesses::turn::emit_retry(CodemodeWsEvent::RetryFinished);
        }
    }

    /// Send one command and report whether the runtime accepted it. A rejected command is
    /// a capability answer, not a fault: older Pi builds have no automatic retry.
    async fn flag(&mut self, command: &str, mut value: Value) -> Result<bool, E> {
        let id = uuid::Uuid::new_v4().to_string();
        value["id"] = json!(id);
        value["type"] = json!(command);
        pi_wire::send(&mut self.input, &value).await?;
        let reply = self.read().await?;
        if reply["type"] != "response" || reply["id"] != id || reply["command"] != command {
            return Err(E::Protocol);
        }
        Ok(reply["success"] == true)
    }

    async fn call(&mut self, command: &str, mut value: Value) -> Result<Value, E> {
        let id = uuid::Uuid::new_v4().to_string();
        value["id"] = json!(id);
        value["type"] = json!(command);
        pi_wire::send(&mut self.input, &value).await?;
        if command == "prompt"
            && let Some(t) = &self.trace
        {
            t.record(
                "adapter",
                "host_to_runtime",
                "prompt",
                "prompt",
                None,
                value.get("id"),
                &value,
            );
        }
        let mut preflight_compacting = false;
        let mut reply = loop {
            let frame = self.read().await?;
            // The setting change is advisory. Admission still uses the
            // matching response and verifies the effective level via get_state.
            if command == "set_thinking_level" && frame["type"] == "thinking_level_changed" {
                continue;
            }
            if self.persistent
                && command == "prompt"
                && compaction_progress(&frame, &mut preflight_compacting)
            {
                self.compaction |= compacted(&frame);
                continue;
            }
            break frame;
        };
        if reply["type"] != "response" || reply["id"] != id || reply["command"] != command {
            return Err(E::Protocol);
        }
        if reply["success"] != true {
            let code = pi_wire::error(&reply["error"]);
            if command == "prompt"
                && code != E::AuthRequired
                && let Some(t) = &self.trace
            {
                t.record(
                    "adapter",
                    "runtime_to_host",
                    "turn_end",
                    "prompt rejected",
                    None,
                    reply.get("id"),
                    &json!({"type":"response","id":reply["id"],"command":"prompt","success":false}),
                );
            }
            return Err(code);
        }
        Ok(reply["data"].take())
    }

    async fn run(
        &mut self,
        input: &Input<'_>,
        state: &Value,
        prompt: String,
        tools: Option<&toolkits::Grant>,
        usage: &mut Option<Value>,
    ) -> Result<(), E> {
        let response = self.call("prompt", json!({"message":prompt})).await?;
        let explicit_settle = match response["disposition"].as_str() {
            None if !self.persistent => false,
            None => return Err(E::Protocol),
            Some("started") => true,
            Some(_) => return Err(E::Protocol),
        };
        // Receipt follows actual provider prompt acceptance, never mere preparation,
        // inventory success, or a failed send.
        if let Some(g) = tools {
            g.accepted_notifications().await.map_err(|_| E::Protocol)?;
        }
        let mut answer = String::new();
        let mut streamed = String::new();
        // Pi identifies the visible assistant message. Only a message that ends the
        // turn carries the final report; an assistant message that yields to a tool
        // is progress narration and never replaces it.
        let mut final_message: Option<String> = None;
        let stream_text = !matches!(input.role, Some(roles::Route::Verify));
        let mut output_bytes = 0;
        let mut tool_executed = false;
        let mut rejected_calls = BTreeMap::new();
        // A failed model request is provisional: Pi may still retry it in this same session.
        // The turn only settles once the harness declines, exhausts, or stops retrying.
        let mut failure: Option<(E, Option<String>)> = None;
        let mut buffered: Option<Value> = None;
        let surface = |code: E, detail: Option<String>| {
            if let Some(detail) = detail
                && (matches!(input.role, Some(roles::Route::Subagent)) || code == E::ProviderFailed)
                && let Some((_, plan)) = tools.and_then(|grant| grant.native_plan())
            {
                let _ = plan.provider_error_detail.set(detail);
            }
            code
        };
        loop {
            let event = match buffered.take() {
                Some(event) => event,
                None => self.read().await?,
            };
            if let Some(t) = &self.trace {
                pi_wire::observe(
                    t,
                    &event,
                    explicit_settle,
                    self.retry,
                    failure.is_some(),
                    state,
                );
            }
            let kind = event["type"].as_str();
            let tool_id = event["toolCallId"].as_str();
            if self.code_only
                && matches!(
                    kind,
                    Some(
                        "tool_call"
                            | "tool_execution_start"
                            | "tool_execution_update"
                            | "tool_execution_end"
                    )
                )
                && (!admit_codemode_event(&event)
                    || tool_id.is_some_and(|id| rejected_calls.contains_key(id)))
            {
                // The verified extension blocks this call before execution.
                // Pi still emits start/end when it returns a tool error to the model.
                let name = required_string(&event["toolName"])?;
                let tool_id = required_string(&event["toolCallId"])?;
                if tools.is_some_and(toolkits::Grant::is_codemode) {
                    match kind {
                        Some("tool_call") => continue,
                        Some("tool_execution_start")
                            if rejected_calls.len() < 1024
                                && !rejected_calls.contains_key(tool_id) =>
                        {
                            rejected_calls.insert(tool_id.to_owned(), name.to_owned());
                            continue;
                        }
                        Some("tool_execution_end")
                            if event["isError"] == true
                                && rejected_calls.remove(tool_id).as_deref() == Some(name) =>
                        {
                            tracing::warn!(
                                event = "runtime_tool_rejected",
                                provider = "pi",
                                tool = %crate::db::conversation_context::raw::diagnostic_text(name),
                                attempt_id = input.capture.map(|(id, _)| id),
                                "Pi returned an error for a tool outside the active grant"
                            );
                            continue;
                        }
                        _ => {}
                    }
                }
                let detail = "Pi reported unexpected activity for a tool outside the Sakti grant.";
                tracing::error!(
                    event = "runtime_tool_policy_violation",
                    provider = "pi",
                    tool = %crate::db::conversation_context::raw::diagnostic_text(name),
                    activity = kind,
                    attempt_id = input.capture.map(|(id, _)| id),
                    "{detail}"
                );
                if let Some((_, plan)) = tools.and_then(|grant| grant.native_plan()) {
                    let _ = plan.provider_error_detail.set(detail.into());
                }
                return Err(E::PolicyUnsupported);
            }
            match event["type"].as_str() {
                Some("compaction_end") if self.persistent && compacted(&event) => {
                    self.compaction = true;
                }
                Some("message_start") if event["message"]["role"] == "assistant" => {
                    streamed.clear();
                }
                Some("message_update")
                    if stream_text && event["assistantMessageEvent"]["type"] == "text_delta" =>
                {
                    let text = event["assistantMessageEvent"]["delta"]
                        .as_str()
                        .ok_or(E::Protocol)?;
                    output_bytes += text.len();
                    if output_bytes > 32768 {
                        return Err(E::ReplyTooLarge);
                    }
                    streamed.push_str(text);
                    if !text.is_empty() {
                        // The recovered attempt is streaming: retry progress no longer applies.
                        self.finish_retry();
                        crate::harnesses::turn::emit_text(input.tx, text.into())
                            .await
                            .map_err(|_| E::Cancelled)?;
                    }
                }
                Some("message_end") if event["message"]["role"] == "assistant" => {
                    let message = &event["message"];
                    if message["provider"] != state["model"]["provider"]
                        || message["model"] != state["model"]["id"]
                    {
                        return Err(E::UnsupportedConfiguration);
                    }
                    if let Some(observed) = crate::db::conversation_context::pi_usage(
                        message,
                        state["model"]["contextWindow"].as_u64(),
                    ) {
                        *usage = Some(observed);
                    }
                    match message["stopReason"].as_str() {
                        Some("toolUse") if tools.is_some() => continue,
                        Some("stop") => {}
                        Some("error") => {
                            let error = &message["errorMessage"];
                            let code = pi_wire::error(error);
                            let detail = pi_wire::error_detail(error);
                            if !self.retry
                                || matches!(code, E::AuthRequired | E::SubscriptionInactive)
                            {
                                // Nothing will retry this request upstream: keep the immediate
                                // terminal outcome and its actionable code.
                                self.finish_retry();
                                return Err(surface(code, detail));
                            }
                            failure = Some((code, detail));
                            continue;
                        }
                        Some("aborted") => return Err(E::Cancelled),
                        _ => return Err(E::Protocol),
                    }
                    let content = message["content"].as_array().ok_or(E::Protocol)?;
                    answer.clear();
                    for chunk in content.iter().filter(|chunk| chunk["type"] == "text") {
                        let text = chunk["text"].as_str().ok_or(E::Protocol)?;
                        if answer.len() + text.len() > 32768 {
                            return Err(E::ReplyTooLarge);
                        }
                        answer.push_str(text);
                    }
                    if message["stopReason"] == "stop" && !answer.trim().is_empty() {
                        final_message = Some(answer.clone());
                    }
                }
                Some("tool_execution_start") => {
                    let name = event["toolName"].as_str().ok_or(E::Protocol)?;
                    if !tools.is_some_and(|grant| grant.allows_tool(name))
                        || (name == "sakti_codemode" && !admit_codemode_event(&event))
                    {
                        return Err(E::PolicyUnsupported);
                    }
                    tool_executed = true;
                }
                Some("agent_end") if !explicit_settle => {
                    // Keep the provisional failure: a following `agent_settled` must settle
                    // with its native cause instead of reporting an empty success.
                    let Some((code, detail)) = failure.clone() else {
                        break;
                    };
                    // Pi emits `auto_retry_start` right after the failed attempt's `agent_end`.
                    // Wait for it instead of settling a turn the harness is about to continue.
                    match timeout(RETRY_SETTLE_PROBE, self.read()).await {
                        Ok(Ok(next)) => buffered = Some(next),
                        Ok(Err(_)) | Err(_) => {
                            self.finish_retry();
                            if let Some(t) = &self.trace {
                                pi_wire::settled(t);
                            }
                            return Err(surface(code, detail));
                        }
                    }
                }
                Some("agent_settled") => {
                    if let Some((code, detail)) = failure.take() {
                        self.finish_retry();
                        return Err(surface(code, detail));
                    }
                    break;
                }
                Some("auto_retry_start") => {
                    let retry = pi_wire::retry_started(&event);
                    let cause = pi_wire::error_detail(&event["errorMessage"]).unwrap_or_default();
                    tracing::info!(
                        event = "provider_retry_waiting",
                        provider = "pi",
                        attempt = retry.attempt,
                        limit = retry.limit,
                        delay_ms = retry.delay_ms,
                        cause = %cause,
                        attempt_id = input.capture.map(|(id, _)| id),
                        "Pi retries the model request in this session; the turn stays open"
                    );
                    self.retrying = true;
                    crate::harnesses::turn::emit_retry(CodemodeWsEvent::RetryWaiting {
                        owner: RetryOwner::Provider,
                        attempt: retry.attempt,
                        limit: retry.limit,
                        delay_ms: retry.delay_ms,
                    });
                }
                Some("auto_retry_end") => {
                    self.finish_retry();
                    if pi_wire::retry_recovered(&event) {
                        // A successful retry supersedes the failure this attempt reported.
                        failure = None;
                        tracing::info!(
                            event = "provider_retry_recovered",
                            provider = "pi",
                            attempt = event["attempt"].as_u64(),
                            attempt_id = input.capture.map(|(id, _)| id),
                            "Pi recovered the model request inside the same turn"
                        );
                    } else {
                        // Exhausted: this is the native terminal outcome of the model request.
                        let error = &event["finalError"];
                        let code = pi_wire::error(error);
                        let detail = pi_wire::error_detail(error);
                        tracing::warn!(
                            event = "provider_retry_exhausted",
                            provider = "pi",
                            attempt = event["attempt"].as_u64(),
                            cause = %detail.as_deref().unwrap_or_default(),
                            attempt_id = input.capture.map(|(id, _)| id),
                            "Pi exhausted its native retries; settling with the native cause"
                        );
                        if let Some(t) = &self.trace {
                            pi_wire::settled(t);
                        }
                        return Err(surface(code, detail));
                    }
                }
                Some("response" | "extension_ui_request") | None => return Err(E::Protocol),
                _ => {}
            }
        }
        if !rejected_calls.is_empty() {
            tracing::error!(
                event = "runtime_tool_policy_violation",
                provider = "pi",
                attempt_id = input.capture.map(|(id, _)| id),
                "Pi settled without returning errors for all rejected tool calls"
            );
            return Err(E::PolicyUnsupported);
        }
        if answer.trim().is_empty() && !tool_executed {
            return Err(E::Protocol);
        }
        let remaining = answer.strip_prefix(&streamed).ok_or(E::Protocol)?;
        if output_bytes + remaining.len() > 32768 {
            return Err(E::ReplyTooLarge);
        }
        if !remaining.is_empty() {
            crate::harnesses::turn::emit_text(input.tx, remaining.into())
                .await
                .map_err(|_| E::Cancelled)?;
        }
        // Publish the boundary evidence only after the whole turn settled and its
        // final message was delivered, so a later failure cannot claim it.
        if let Some(answer) = final_message
            && let Some((_, plan)) = tools.and_then(|grant| grant.native_plan())
        {
            let _ = plan.final_message.set(answer);
        }
        Ok(())
    }
}

fn required_string(value: &Value) -> Result<&str, E> {
    value
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
        .ok_or(E::Protocol)
}

fn onboarding_checkpoint_advanced(history: &str, previous: Option<&str>, prompt: &str) -> bool {
    // A successful RPC reply alone cannot prove the session file flushed.
    // The restored prefix must still be present, followed by this exchange.
    let suffix = match previous {
        Some(prior) => history.strip_prefix(prior),
        None => history.split_once('\n').map(|(_, entries)| entries),
    };
    let Some(suffix) = suffix else {
        return false;
    };
    let mut user_matches = false;
    let mut finished = false;
    for line in suffix.lines() {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            return false;
        };
        if entry["type"] != "message" {
            continue;
        }
        let message = &entry["message"];
        match message["role"].as_str() {
            Some("user") => {
                user_matches = message["content"].as_str() == Some(prompt)
                    || message["content"].as_array().is_some_and(|blocks| {
                        matches!(blocks.as_slice(), [text] if text["type"] == "text" && text["text"].as_str() == Some(prompt))
                    });
                finished = false;
            }
            Some("assistant") if user_matches => finished = message["stopReason"] == "stop",
            _ => (),
        }
    }
    finished
}

async fn describe(rpc: &mut Rpc, record: &Record) -> Result<AgentDescriptor, E> {
    let result = rpc.call("get_available_models", json!({})).await?;
    let mut models = Vec::<AgentModel>::new();
    for model in result["models"]
        .as_array()
        .ok_or(E::Protocol)?
        .iter()
        .take(128)
    {
        let provider = required_string(&model["provider"])?;
        let id = required_string(&model["id"])?;
        let model_id = format!("{provider}/{id}");
        if model_id.len() > 256 || models.iter().any(|model| model.model_id == model_id) {
            return Err(E::Protocol);
        }
        models.push(AgentModel {
            model_id,
            name: required_string(&model["name"]).unwrap_or(id).into(),
        });
    }
    if models.is_empty() {
        return Err(E::AuthRequired);
    }
    Ok(AgentDescriptor {
        agent_id: record.key().into(),
        name: record.name.clone(),
        availability: AgentAvailability::Available,
        models,
        options: vec![AgentOption {
            option_id: "thought_level".into(),
            name: "Reasoning".into(),
            values: THINKING.iter().map(|level| (*level).into()).collect(),
        }],
    })
}

async fn configure(rpc: &mut Rpc, input: &Input<'_>) -> Result<Value, E> {
    // Temporary upstream failures stay inside this session instead of ending the turn.
    // A rejected command is an older runtime without native retry: keep the terminal path.
    rpc.retry = rpc.flag("set_auto_retry", json!({"enabled":true})).await?;
    tracing::info!(
        event = "provider_retry_capability",
        provider = "pi",
        native_retry = rpc.retry,
        attempt_id = input.capture.map(|(id, _)| id),
        "Pi automatic retry capability probed"
    );
    rpc.call("set_auto_compaction", json!({"enabled":rpc.persistent}))
        .await?;
    if let Some(model) = input.config.model.as_deref() {
        let (provider, id) = config::model(model).ok_or(E::UnsupportedConfiguration)?;
        rpc.call("set_model", json!({"provider":provider, "modelId":id}))
            .await?;
    }
    let mut level = None;
    for (key, value) in &input.config.options {
        if !matches!(
            key.as_str(),
            "thought_level" | "thinking_level" | "thinkingLevel" | "thinking"
        ) || level.is_some()
            || !THINKING.contains(&value.as_str())
        {
            return Err(E::UnsupportedConfiguration);
        }
        level = Some(value.as_str());
    }
    if let Some(level) = level {
        rpc.call("set_thinking_level", json!({"level":level}))
            .await?;
    }
    let state = rpc.call("get_state", json!({})).await?;
    let provider = required_string(&state["model"]["provider"])?;
    let model = required_string(&state["model"]["id"])?;
    if (rpc.persistent && state["autoCompactionEnabled"] != true)
        || state["isStreaming"] != false
        || state["isCompacting"] != false
        || state["pendingMessageCount"] != 0
        || level.is_some_and(|value| state["thinkingLevel"] != value)
        || input
            .config
            .model
            .as_deref()
            .is_some_and(|id| id != format!("{provider}/{model}"))
    {
        return Err(E::UnsupportedConfiguration);
    }
    Ok(state)
}

pub(in super::super::super) async fn exchange(
    root: &Path,
    cwd: &Path,
    record: &Record,
    executable: &Path,
    input: Option<&Input<'_>>,
    cancellation: (watch::Receiver<bool>, watch::Receiver<bool>),
    grant: Option<&Arc<toolkits::Grant>>,
) -> Result<Ready, RunFailure> {
    exchange_inner(
        root,
        cwd,
        record,
        executable,
        input,
        cancellation,
        grant,
        false,
    )
    .await
}

/// Explicit singleton bridge. Never fall back to an unarmed/no-tools turn.
pub(in super::super::super) async fn exchange_codemode(
    root: &Path,
    cwd: &Path,
    record: &Record,
    executable: &Path,
    input: &Input<'_>,
    cancellation: (watch::Receiver<bool>, watch::Receiver<bool>),
    grant: &Arc<toolkits::Grant>,
) -> Result<Ready, RunFailure> {
    if !grant.allows_tool("sakti_codemode") {
        return Err(turn::fail(E::PolicyUnsupported, false));
    }
    grant
        .with_clock(exchange_inner(
            root,
            cwd,
            record,
            executable,
            Some(input),
            cancellation,
            Some(grant),
            true,
        ))
        .await
}

#[allow(
    clippy::too_many_arguments,
    reason = "Common launch; caller explicitly chooses strict or legacy transport"
)]
async fn exchange_inner(
    root: &Path,
    cwd: &Path,
    record: &Record,
    executable: &Path,
    input: Option<&Input<'_>>,
    cancellation: (watch::Receiver<bool>, watch::Receiver<bool>),
    grant: Option<&Arc<toolkits::Grant>>,
    code_only: bool,
) -> Result<Ready, RunFailure> {
    let pre = |error| turn::fail(error, false);
    if *cancellation.0.borrow() || *cancellation.1.borrow() {
        return Err(pre(E::Cancelled));
    }
    let private_cwd = code_only || input.is_none_or(|input| input.role.is_some());
    if private_cwd {
        roles::private_empty(cwd).map_err(pre)?;
    }
    let grant = match grant {
        Some(grant) if grant.is_snapshot() && !grant.active().await => None,
        other => other,
    };
    let native = grant.and_then(|grant| grant.native_plan());
    let native_worker = grant.and_then(|grant| grant.native_worker());
    let requested_previous = native.and_then(|(_, plan)| plan.previous.as_deref());
    let legacy_onboarding = grant.is_some_and(|g| g.is_pi_onboarding());
    let opted_in = native.is_some_and(|(_, p)| p.delivery.is_some());
    let scope = if legacy_onboarding {
        Some("onboarding")
    } else {
        grant.and_then(|g| g.continuity_role())
    };
    let review_session = grant.and_then(|g| g.review_session()).is_some();
    if opted_in
        && (!code_only
            || scope.is_none()
            || native.and_then(|(_, p)| p.delivery) != Some(InstructionDelivery::Native))
    {
        return Err(pre(E::PolicyUnsupported));
    }
    let persistent = legacy_onboarding || opted_in;
    if requested_previous.is_some_and(|prior| prior.vibe_session.is_some()) {
        return Err(pre(E::PolicyUnsupported));
    }
    let bootstrap = input
        .is_none()
        .then(|| config::inventory().into_iter().next())
        .flatten();
    let selected = input
        .and_then(|input| input.config.model.as_deref())
        .or_else(|| bootstrap.as_ref().map(|model| model.model_id.as_str()));
    let stamp = if opted_in {
        Some(roles::runtime(record, &[executable]).map_err(pre)?)
    } else {
        None
    };
    // An old generic tag is not an executable stamp. Never replace a session
    // during recovery of an exact interrupted exchange.
    let previous = if opted_in {
        requested_previous.filter(|p| {
            p.runtime.as_deref() == stamp.as_deref()
                && native.is_some_and(|(s, _)| s == &p.selection)
                && p.effective_model.is_some()
                && selected.is_none_or(|s| p.effective_model.as_deref() == Some(s))
        })
    } else {
        requested_previous
    };
    let replacing = requested_previous.is_some() && previous.is_none();
    if replacing
        && (review_session || native.is_some_and(|(_, p)| p.required_onboarding_identity.is_some()))
    {
        return Err(pre(E::PolicyUnsupported));
    }
    let mut for_launch = native.map(|(_, plan)| plan.clone());
    if replacing && let Some(plan) = for_launch.as_mut() {
        plan.previous = None;
    }
    let mut command = Command::new(executable);
    command.current_dir(cwd);
    let mut session = pi::prepare_role(
        &mut command,
        root,
        cwd,
        record,
        executable,
        (selected, for_launch.as_ref()),
        if native_worker.is_some() {
            pi::LaunchMode::WorkerRpc
        } else if persistent {
            pi::LaunchMode::OnboardingRpc
        } else {
            pi::LaunchMode::NativeRpc
        },
    )
    .map_err(pre)?
    .ok_or_else(|| pre(E::PolicyUnsupported))?;
    if let Some((run, store)) = native_worker {
        if !code_only
            || cwd != store.join("cwd")
            || !crate::worker_execution::native_resume::matches_store(run, store)
        {
            return Err(pre(E::PolicyUnsupported));
        }
        command.arg("--session").arg(store.join("session"));
        // SAFETY: umask is async-signal-safe and affects only the child.
        unsafe {
            command.pre_exec(|| {
                libc::umask(0o077);
                Ok(())
            });
        }
    }
    if let Some(stamp) = &stamp {
        session.runtime.clone_from(stamp);
    }
    if replacing {
        let prior = requested_previous.ok_or_else(|| pre(E::Protocol))?;
        let (fresh, salt) = session
            .profile
            .as_ref()
            .ok_or_else(|| pre(E::AuthRequired))?;
        if !same_profile(
            &command,
            selected,
            (fresh, salt),
            (&prior.profile, &prior.binding_salt),
        )
        .map_err(pre)?
        {
            return Err(pre(E::AuthRequired));
        }
    }
    let mut pre_offer = None;
    let mut applied_system = None;
    if persistent {
        let role = scope.ok_or_else(|| pre(E::PolicyUnsupported))?;
        let proof = native.and_then(|(_, p)| p.required_onboarding_identity.as_ref());
        if let Some((profile, salt)) = &session.profile {
            let stamp = roles::runtime(record, &[executable]).and_then(|actual| {
                if opted_in && actual != session.runtime {
                    Err(E::PolicyUnsupported)
                } else {
                    Ok(witness_runtime(role, &actual))
                }
            });
            if let Some(old) = proof {
                if stamp.as_ref().ok() != Some(&old.runtime) {
                    return Err(pre(E::PolicyUnsupported));
                }
                // prepare_role generated a fresh salt for a replacement without
                // a checkpoint. Bind the *same* loaded credential profile under
                // the original salt, without exposing either key in a receipt.
                if !same_profile(
                    &command,
                    selected,
                    (profile, salt),
                    (&old.profile, &old.salt),
                )
                .map_err(pre)?
                {
                    return Err(pre(E::AuthRequired));
                }
            }
            if let Ok(runtime) = stamp {
                pre_offer = Some(crate::plan::native::PiPreOffer {
                    runtime,
                    salt: salt.clone(),
                    profile: profile.clone(),
                });
            }
        } else if proof.is_some() {
            return Err(pre(E::AuthRequired));
        }
        let instructions = input
            .and_then(|input| input.prompt[0]["text"].as_str())
            .ok_or_else(|| pre(E::Protocol))?;
        if opted_in && let Some((_, plan)) = native {
            let actual = plan.native_instructions(instructions, previous.is_some());
            if actual.len() > 128 * 1024 {
                return Err(pre(E::ReplyTooLarge));
            }
            applied_system = Some(actual);
        }
        session
            .system_prompt(
                &mut command,
                applied_system.as_deref().unwrap_or(instructions),
            )
            .map_err(pre)?;
    }
    if let Some(prior) = previous
        && prior
            .runtime
            .as_ref()
            .is_some_and(|runtime| runtime != &session.runtime)
        && !session.matches_legacy_runtime(root, record, prior)
    {
        return Err(pre(E::PolicyUnsupported));
    }
    if !code_only {
        command.args([
            "--no-extensions",
            "--no-skills",
            "--no-prompt-templates",
            "--no-themes",
            "--no-context-files",
            "--no-approve",
            "--offline",
        ]);
    }
    let bridge = grant
        .map(|grant| toolkits::mcp::Bridge::prepare(&mut command, grant))
        .transpose()
        .map_err(|_| pre(E::PolicyUnsupported))?;
    if bridge.is_some() {
        let extension = command
            .as_std()
            .get_envs()
            .find_map(|(key, value)| {
                (key == "SAKTI_PI_LIFECYCLE_EXTENSION")
                    .then_some(value)
                    .flatten()
                    .map(ToOwned::to_owned)
            })
            .ok_or_else(|| pre(E::PolicyUnsupported))?;
        if code_only {
            codemode_launch_args(&mut command, Path::new(&extension)).map_err(pre)?;
        } else {
            command
                .arg("--extension")
                .arg(extension)
                .arg("--no-builtin-tools");
        }
    } else if code_only {
        return Err(pre(E::PolicyUnsupported));
    } else {
        command.arg("--no-tools");
    }
    let mut tree = if let Some(op) = grant.and_then(|g| g.worker_operation()) {
        let (root, op) = (root.to_owned(), op.to_owned());
        tokio::task::spawn_blocking(move || Tree::required_worker_scope(command, &root, &op))
            .await
            .map_err(|_| pre(E::Unavailable))?
    } else {
        Tree::managed(command, root, None)
    }
    .map_err(pre)?;
    let mut rpc = Rpc {
        trace: None,
        code_only,
        input: tree.child.stdin.take().expect("piped stdin"),
        output: BufReader::new(tree.child.stdout.take().expect("piped stdout")),
        budget: pi_wire::Budget::default(),
        persistent: opted_in,
        compaction: false,
        retry: false,
        retrying: false,
    };
    if let Some(bridge) = &bridge {
        bridge.bind(tree.child.id().ok_or_else(|| pre(E::Protocol))?);
    }
    let mut sent = false;
    let mut offered_tools = false;
    let mut confirmed_session = false;
    let mut effective_model = None;
    let mut rendered = None;
    let mut observation = TurnObservation::default();
    let result = tokio::select! {
        biased;
        _ = turn::stopped(cancellation.0) => Err(E::Cancelled),
        _ = turn::stopped(cancellation.1) => Err(E::Cancelled),
        result = turn::run_with_budget(input.and_then(|input| input.role), if code_only { 660 } else { 180 }, async {
            tree.verify()?;
            if let Some(g)=grant { g.worker_gate(Some(tree.child.id().ok_or(E::Protocol)?)).await?; }
            let descriptor = timeout(Duration::from_secs(15), describe(&mut rpc, record))
                .await.map_err(|_| E::Timeout)??;
            let Some(input) = input else {
                return Ok(Ready { descriptor, completion: None });
            };
            let state = timeout(Duration::from_secs(15), configure(&mut rpc, input))
                .await.map_err(|_| E::Timeout)??;
            let id = required_string(&state["sessionId"])?;
            if opted_in && state["sessionFile"].as_str().map(Path::new) != Some(session.session().as_path()) {
                return Err(E::PolicyUnsupported);
            }
            if previous.is_some_and(|prior| prior.session_id != id) {
                return Err(E::PolicyUnsupported);
            }
            let model = format!("{}/{}", required_string(&state["model"]["provider"])?, required_string(&state["model"]["id"])?);
            if previous.and_then(|p|p.effective_model.as_ref()).is_some_and(|prior|prior != &model) {
                return Err(E::UnsupportedConfiguration);
            }
            if opted_in && roles::runtime(record, &[executable])? != session.runtime {
                return Err(E::PolicyUnsupported);
            }
            // A launch/restore error is not a witness. Require the exact session
            // response before a stopped, bridge-withheld review can be resumed.
            confirmed_session = true;
            let worker_prompt = if let Some((run, store)) = native_worker {
                use crate::worker_execution::native_resume::{Request, Response, evidence, worker_message};
                let grant = grant.ok_or(E::PolicyUnsupported)?;
                tracing::debug!(event = "pi_worker_session_checked", stage = "open");
                let Response::Open { store: admitted, restore } =
                    grant.worker_native_request(Request::Open).await?
                else {
                    return Err(E::PolicyUnsupported);
                };
                if admitted != *store
                    || state["sessionFile"].as_str().map(Path::new) != Some(store.join("session").as_path())
                    || restore.as_deref().is_some_and(|expected| expected != id)
                {
                    return Err(E::PolicyUnsupported);
                }
                let policy = evidence::pi_codemode_policy(
                    run, &model, required_string(&state["thinkingLevel"])?,
                ).ok_or(E::UnsupportedConfiguration)?;
                tracing::debug!(event = "pi_worker_session_checked", stage = "ready");
                let response = grant.worker_native_request(Request::Ready {
                    id: id.into(), policy, bridge_context: None,
                }).await?;
                let task = worker_message(run, &input.prompt[2], response)?;
                let task = format!("Current Worker task (JSON string): {}", json!(task));
                if restore.is_some() {
                    Some(task)
                } else {
                    let instructions = input.prompt[0]["text"].as_str().ok_or(E::Protocol)?;
                    Some(format!("{instructions}\n\n{task}"))
                }
            } else {
                None
            };
            let mut seeded = false;
            let mut prompt = if let Some(prompt) = worker_prompt {
                prompt
            } else if opted_in {
                let (_, plan) = native.ok_or(E::Protocol)?;
                let (actual, seed) = native_prompt(&input.prompt, plan, previous.is_some())?;
                if replacing && !seed { return Err(E::PolicyUnsupported); }
                seeded = seed;
                actual
            } else if legacy_onboarding {
                input.prompt[1]["text"].as_str().ok_or(E::Protocol)?.to_owned()
            } else {
                input.prompt.as_array().ok_or(E::Protocol)?.iter()
                    .map(|block| block["text"].as_str().ok_or(E::Protocol))
                    .collect::<Result<Vec<_>, _>>()?.join("\n\n")
            };
            let active_grant = grant.filter(|_| bridge.as_ref().is_some_and(|bridge| bridge.ready()));
            tracing::debug!(
                event = "pi_role_tool_transport",
                offered = grant.is_some(),
                ready = active_grant.is_some(),
            );
            if code_only && active_grant.is_none() { return Err(E::PolicyUnsupported); }
            if let (Some(bridge), Some(grant)) = (&bridge, active_grant) {
                if !code_only {
                    prompt.push_str("\n\n");
                    prompt.push_str(&grant.guidance());
                }
                grant.confirm_index().await?;
                grant.worker_gate(None).await?;
                grant.bind_approval_session(id);
                if !opted_in {
                    offered_tools = true;
                    bridge.arm();
                }
            } else {
                prompt.push_str("\n\n");
                prompt.push_str(NO_SAKTI_TOOLS);
            }
            if prompt.len() > 256 * 1024 {
                return Err(E::ReplyTooLarge);
            }
            tree.verify()?;
            if private_cwd {
                roles::private_empty(cwd)?;
            }
            if opted_in && !grant.is_some_and(|g| g.private_instructions()) {
                let transition = if previous.is_some() { "continued" } else if seeded || replacing { "replacement" } else { "started" };
                input.record_continuity(root, &json!({"type":"prompt","message":&prompt}), Some(&model),
                    applied_system.as_deref(), InstructionDelivery::Native, None, transition).await;
            } else if !grant.is_some_and(|g|g.private_instructions()){
                let capture = if legacy_onboarding {
                    json!({"instruction_delivery":"pi_system_prompt","session":if previous.is_some() {"resumed"} else {"new"},"prompt":prompt})
                } else {
                    json!(prompt)
                };
                input.record(root, &capture, Some(&model)).await;
            }
            if opted_in {
                if review_session && !grant.ok_or(E::PolicyUnsupported)?.active().await {
                    return Err(E::Cancelled);
                }
                let bridge = bridge.as_ref().ok_or(E::PolicyUnsupported)?;
                offered_tools = true;
                bridge.arm();
            }
            if persistent { rendered = Some(prompt.clone()); }
            sent = true;
            let mut usage = None;
            rpc.trace=input.trace(root,grant.map(Arc::as_ref));
            let outcome = rpc.run(input, &state, prompt, active_grant.map(Arc::as_ref), &mut usage).await;
            if let (Some((operation, _)), Some(usage)) = (input.capture, usage) {
                crate::db::conversation_context::usage(root, operation, usage).await;
            }
            outcome?;
            if let Some(bridge) = &bridge {
                bridge.finish().await;
            }
            if opted_in {
                // Only current contextUsage, never cumulative tokens or cache totals.
                let stats = timeout(Duration::from_secs(2), rpc.call("get_session_stats", json!({}))).await;
                if let Ok(Ok(stats)) = stats {
                    observation.usage = occupancy(&stats, &state, id, &session.runtime);
                }
                if rpc.compaction {
                    let (operation, _) = input.capture.ok_or(E::Protocol)?;
                    observation.compaction_id = Some(format!("pi:{id}:{operation}"));
                }
            }
            if persistent {
                effective_model = Some(model);
            }
            if grant.is_some_and(|grant| grant.snapshot_rejected()) {
                return Err(E::Protocol);
            }
            Ok(Ready { descriptor, completion: Some(RunCompletion { provider_session_id: Some(id.into()) }) })
        }) => result,
    };
    if sent && let Some(grant) = grant {
        grant.revoke();
    }
    drop(bridge);
    // A cancelled turn may have been interrupted inside a native retry wait: clear the
    // progress it published and tell Pi to abandon the pending retry before the abort.
    rpc.finish_retry();
    if matches!(result, Err(E::Cancelled | E::Timeout)) {
        let _ = timeout(
            Duration::from_millis(200),
            pi_wire::send(&mut rpc.input, &json!({"type":"abort_retry"})),
        )
        .await;
        let _ = timeout(
            Duration::from_millis(200),
            pi_wire::send(&mut rpc.input, &json!({"type":"abort"})),
        )
        .await;
    }
    drop(rpc);
    if let Err(error) = tree.reap().await {
        if let Some(grant) = grant {
            grant.worker_reap_failed().await;
        }
        return Err(turn::fail(error, sent));
    }
    if persistent
        && result.is_err()
        && !sent
        && !offered_tools
        && (!review_session || confirmed_session)
        && let Some((_, plan)) = native
        && let Some(boundary) = pre_offer
    {
        let _ = plan.stopped_before_offer.set(boundary);
    }
    let result = result.map_err(|error| turn::fail(error, sent))?;
    if let Some((selection, plan)) = native
        && let Some(id) = result
            .completion
            .as_ref()
            .and_then(|value| value.provider_session_id.as_deref())
        && let Some(mut checkpoint) = session
            .checkpoint(cwd, id, selection)
            .map_err(|error| turn::fail(error, sent))?
    {
        if persistent
            && !rendered.as_deref().is_some_and(|prompt| {
                onboarding_checkpoint_advanced(
                    &checkpoint.history,
                    previous.map(|p| p.history.as_str()),
                    prompt,
                )
            })
        {
            return Err(turn::fail(E::Protocol, sent));
        }
        if opted_in {
            plan.observation
                .set(observation)
                .map_err(|_| turn::fail(E::Protocol, sent))?;
        }
        checkpoint.effective_model = effective_model;
        plan.completed
            .set(checkpoint)
            .map_err(|_| turn::fail(E::Protocol, sent))?;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::onboarding_checkpoint_advanced;

    #[test]
    fn native_prompt_decodes_one_message_without_instructions_or_replayed_history() {
        use serde_json::json;
        let payload = json!([
            {"text":"DO NOT echo these standing instructions."},
            {"text":"Completed Host exchanges (JSON): [{\"user\":\"old\",\"assistant\":\"answer\"}]"},
            {"text":format!("Current user message (JSON string): {}", json!("which \"API\"?"))}
        ]);
        let mut plan = super::NativePlan::default();
        let (followup, seed) = super::native_prompt(&payload, &plan, true).unwrap();
        assert_eq!(followup, "which \"API\"?");
        assert!(!seed);
        let (first, seed) = super::native_prompt(&payload, &plan, false).unwrap();
        assert!(seed && first.contains("answer") && !first.contains("DO NOT"));
        plan.turn_context = Some("Project B".into());
        let (changed, seed) = super::native_prompt(&payload, &plan, true).unwrap();
        assert!(!seed && changed.contains("Project B") && !changed.contains("answer"));
        let mut command = payload;
        command[2]["text"] = json!("Current user message (JSON string): \"/compact\"");
        let (safe, _) =
            super::native_prompt(&command, &super::NativePlan::default(), true).unwrap();
        assert_eq!(safe, "Current user message\n/compact");
    }

    #[test]
    fn observes_successful_compaction_and_same_session_window_not_cache_billing() {
        use serde_json::json;
        let state = json!({"sessionId":"a","model":{"provider":"p","id":"m","contextWindow":8000}});
        let mut stats = json!({"sessionId":"a","contextUsage":{"tokens":4000,"contextWindow":8000},
            "tokens":{"total":12345,"cacheRead":8192}});
        let a = super::occupancy(&stats, &state, "a", "stamp").unwrap();
        stats["tokens"]["cacheRead"] = json!(1);
        assert_eq!(
            super::occupancy(&stats, &state, "a", "stamp")
                .unwrap()
                .occupied_tokens,
            a.occupied_tokens
        );
        stats["contextUsage"]["tokens"] = serde_json::Value::Null;
        assert!(super::occupancy(&stats, &state, "a", "stamp").is_none());
        stats["contextUsage"]["tokens"] = json!(0);
        assert!(super::occupancy(&stats, &state, "b", "stamp").is_none());
        let mut event =
            json!({"type":"compaction_end","aborted":false,"result":{"firstKeptEntryId":"123"}});
        let mut started = false;
        assert!(super::compaction_progress(&event, &mut started) && super::compacted(&event));
        assert!(!super::compaction_progress(
            &json!({"type":"tool_execution_start"}),
            &mut started
        ));
        assert!(!super::compaction_progress(
            &json!({"type":"response","id":"unexpected"}),
            &mut started
        ));
        event["aborted"] = json!(true);
        assert!(!super::compacted(&event));
        assert!(!super::compacted(
            &json!({"type":"compaction_end","aborted":false,"errorMessage":"failed"})
        ));
        assert_ne!(
            super::witness_runtime("leader", "stamp"),
            super::witness_runtime("captain", "stamp")
        );
        assert_eq!(super::witness_runtime("onboarding", "stamp"), "stamp");
    }

    #[test]
    fn onboarding_checkpoint_requires_a_persisted_current_exchange() {
        let prior = concat!(
            "{\"type\":\"session\"}\n",
            "{\"type\":\"message\",\"message\":{\"role\":\"user\",\"content\":\"hi?\"}}\n",
            "{\"type\":\"message\",\"message\":{\"role\":\"assistant\",\"stopReason\":\"stop\"}}\n",
        );
        let pending = format!(
            "{prior}{{\"type\":\"message\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"text\",\"text\":\"hi?\"}}]}}}}\n"
        );
        let complete = format!(
            "{pending}{{\"type\":\"message\",\"message\":{{\"role\":\"assistant\",\"stopReason\":\"stop\"}}}}\n"
        );
        assert!(onboarding_checkpoint_advanced(prior, None, "hi?"));
        assert!(!onboarding_checkpoint_advanced(prior, Some(prior), "hi?"));
        assert!(!onboarding_checkpoint_advanced(
            &pending,
            Some(prior),
            "hi?"
        ));
        assert!(onboarding_checkpoint_advanced(
            &complete,
            Some(prior),
            "hi?"
        ));
        assert!(!onboarding_checkpoint_advanced(
            &complete,
            Some(prior),
            "different input"
        ));
    }
}
