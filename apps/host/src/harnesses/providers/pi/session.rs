//! Native Pi RPC for discovery, Captain, and independent Verify.
use super::super::super::{
    process::Tree,
    registry::Record,
    roles, toolkits,
    turn::{self, Input, Ready},
};
use super::{self as pi, config, wire as pi_wire};
use crate::plan::native::PiPreOffer;
use sakti_protocol::{AgentAvailability, AgentDescriptor, AgentModel, AgentOption};
use sakti_runtime_contract::{RunCompletion, RunErrorCode as E, RunFailure};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc, time::Duration};
use tokio::{
    io::BufReader,
    process::{ChildStdin, ChildStdout, Command},
    sync::watch,
    time::timeout,
};

type ProviderKeys = std::collections::BTreeMap<std::ffi::OsString, std::ffi::OsString>;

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

impl PiPreOffer {
    /// Read local runtime/profile bindings only. No process, provider probe,
    /// session preparation or credential material leaves this check.
    pub(crate) fn validate(&self, root: &Path, model: Option<&str>) -> Result<(), E> {
        let record = super::super::super::registry::get("pi").ok_or(E::Unavailable)?;
        let exe = roles::candidates(root, record, Some(roles::Route::Onboarding))?
            .into_iter()
            .next()
            .ok_or(E::Unavailable)?;
        if roles::runtime(record, &[&exe])? != self.runtime {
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

struct Rpc {
    code_only: bool,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    budget: pi_wire::Budget,
}

impl Rpc {
    async fn read(&mut self) -> Result<Value, E> {
        let line = self.budget.read(&mut self.output).await?;
        serde_json::from_slice(&line).map_err(|_| E::Protocol)
    }

    async fn call(&mut self, command: &str, mut value: Value) -> Result<Value, E> {
        let id = uuid::Uuid::new_v4().to_string();
        value["id"] = json!(id);
        value["type"] = json!(command);
        pi_wire::send(&mut self.input, &value).await?;
        let mut reply = self.read().await?;
        if reply["type"] != "response" || reply["id"] != id || reply["command"] != command {
            return Err(E::Protocol);
        }
        if reply["success"] != true {
            return Err(pi_wire::error(&reply["error"]));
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
            None => false,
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
        let stream_text = !matches!(input.role, Some(roles::Route::Verify));
        let mut output_bytes = 0;
        let mut tool_executed = false;
        loop {
            let event = self.read().await?;
            if self.code_only
                && matches!(
                    event["type"].as_str(),
                    Some(
                        "tool_call"
                            | "tool_execution_start"
                            | "tool_execution_update"
                            | "tool_execution_end"
                    )
                )
                && !admit_codemode_event(&event)
            {
                return Err(E::PolicyUnsupported);
            }
            match event["type"].as_str() {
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
                        Some("error") => return Err(pi_wire::error(&message["errorMessage"])),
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
                Some("agent_end") if !explicit_settle => break,
                Some("agent_settled") => break,
                Some("response" | "extension_ui_request") | None => return Err(E::Protocol),
                _ => {}
            }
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
    rpc.call("set_auto_retry", json!({"enabled":false})).await?;
    rpc.call("set_auto_compaction", json!({"enabled":false}))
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
    if state["isStreaming"] != false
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
    let previous = native.and_then(|(_, plan)| plan.previous.as_deref());
    let pi_onboarding = grant.is_some_and(|g| g.is_pi_onboarding());
    if previous.is_some_and(|prior| prior.vibe_session.is_some()) {
        return Err(pre(E::PolicyUnsupported));
    }
    let bootstrap = input
        .is_none()
        .then(|| config::inventory().into_iter().next())
        .flatten();
    let selected = input
        .and_then(|input| input.config.model.as_deref())
        .or_else(|| bootstrap.as_ref().map(|model| model.model_id.as_str()));
    let mut command = Command::new(executable);
    command.current_dir(cwd);
    let session = pi::prepare_role(
        &mut command,
        root,
        cwd,
        record,
        executable,
        (selected, native.map(|(_, plan)| plan)),
        if pi_onboarding {
            pi::LaunchMode::OnboardingRpc
        } else {
            pi::LaunchMode::NativeRpc
        },
    )
    .map_err(pre)?
    .ok_or_else(|| pre(E::PolicyUnsupported))?;
    let mut pre_offer = None;
    if pi_onboarding {
        let proof = native.and_then(|(_, p)| p.required_onboarding_identity.as_ref());
        if let Some((profile, salt)) = &session.profile {
            let stamp = roles::runtime(record, &[executable]);
            if let Some(old) = proof {
                if stamp.as_ref().ok() != Some(&old.runtime) {
                    return Err(pre(E::PolicyUnsupported));
                }
                // prepare_role generated a fresh salt for a replacement without
                // a checkpoint. Bind the *same* loaded credential profile under
                // the original salt, without exposing either key in a receipt.
                let matches = if salt == &old.salt {
                    profile == &old.profile
                } else {
                    let model = configured(selected).map_err(pre)?;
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
                    profile_id(model.as_ref(), salt, &keys).map_err(pre)? == *profile
                        && profile_id(model.as_ref(), &old.salt, &keys).map_err(pre)? == old.profile
                };
                if !matches {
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
        session
            .system_prompt(&mut command, instructions)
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
        code_only,
        input: tree.child.stdin.take().expect("piped stdin"),
        output: BufReader::new(tree.child.stdout.take().expect("piped stdout")),
        budget: pi_wire::Budget::default(),
    };
    if let Some(bridge) = &bridge {
        bridge.bind(tree.child.id().ok_or_else(|| pre(E::Protocol))?);
    }
    let mut sent = false;
    let mut offered_tools = false;
    let mut effective_model = None;
    let result = tokio::select! {
        biased;
        _ = turn::stopped(cancellation.0) => Err(E::Cancelled),
        _ = turn::stopped(cancellation.1) => Err(E::Cancelled),
        result = toolkits::active_timeout(Duration::from_secs(if code_only { 660 } else { 180 }), async {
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
            if previous.is_some_and(|prior| prior.session_id != id) {
                return Err(E::PolicyUnsupported);
            }
            let mut prompt = if pi_onboarding {
                input.prompt[1]["text"].as_str().ok_or(E::Protocol)?.to_owned()
            } else {
                input.prompt.as_array().ok_or(E::Protocol)?.iter()
                    .map(|block| block["text"].as_str().ok_or(E::Protocol))
                    .collect::<Result<Vec<_>, _>>()?.join("\n\n")
            };
            let active_grant = grant.filter(|_| bridge.as_ref().is_some_and(|bridge| bridge.ready()));
            if code_only && active_grant.is_none() { return Err(E::PolicyUnsupported); }
            tracing::debug!(
                event = "pi_role_tool_transport",
                offered = grant.is_some(),
                ready = active_grant.is_some(),
            );
            if let (Some(bridge), Some(grant)) = (&bridge, active_grant) {
                if !code_only {
                    prompt.push_str("\n\n");
                    prompt.push_str(&grant.guidance());
                }
                grant.confirm_index().await?;
                grant.worker_gate(None).await?;
                offered_tools = true;
                bridge.arm();
            } else {
                prompt.push_str("\n\n");
                prompt.push_str(turn::NO_SAKTI_TOOLS);
            }
            if prompt.len() > 256 * 1024 {
                return Err(E::ReplyTooLarge);
            }
            tree.verify()?;
            if private_cwd {
                roles::private_empty(cwd)?;
            }
            let model = format!("{}/{}", required_string(&state["model"]["provider"])?, required_string(&state["model"]["id"])?);
            if previous.and_then(|p|p.effective_model.as_ref()).is_some_and(|prior|prior != &model) {
                return Err(E::UnsupportedConfiguration);
            }
            if !grant.is_some_and(|g|g.private_instructions()){
                let capture = if pi_onboarding {
                    json!({"instruction_delivery":"pi_system_prompt","session":if previous.is_some() {"resumed"} else {"new"},"prompt":prompt})
                } else {
                    json!(prompt)
                };
                input.record(root, &capture, Some(&model)).await;
            }
            sent = true;
            let mut usage = None;
            let outcome = rpc.run(input, &state, prompt, active_grant.map(Arc::as_ref), &mut usage).await;
            if let (Some((operation, _)), Some(usage)) = (input.capture, usage) {
                crate::db::conversation_context::usage(root, operation, usage).await;
            }
            outcome?;
            if pi_onboarding {
                effective_model = Some(model);
            }
            if let Some(bridge) = &bridge {
                bridge.finish().await;
            }
            if grant.is_some_and(|grant| grant.snapshot_rejected()) {
                return Err(E::Protocol);
            }
            Ok(Ready { descriptor, completion: Some(RunCompletion { provider_session_id: Some(id.into()) }) })
        }) => result.unwrap_or(Err(E::Timeout)),
    };
    if sent && let Some(grant) = grant {
        grant.revoke();
    }
    drop(bridge);
    if matches!(result, Err(E::Cancelled | E::Timeout)) {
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
    if pi_onboarding
        && result.is_err()
        && !sent
        && !offered_tools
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
        if pi_onboarding
            && !input
                .and_then(|input| input.prompt[1]["text"].as_str())
                .is_some_and(|prompt| {
                    onboarding_checkpoint_advanced(
                        &checkpoint.history,
                        previous.map(|p| p.history.as_str()),
                        prompt,
                    )
                })
        {
            return Err(turn::fail(E::Protocol, sent));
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
