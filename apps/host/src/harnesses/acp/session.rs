use super::super::{
    acp::{Frame, Rpc},
    codedb_vibe, launch,
    process::Tree,
    providers,
    registry::Record,
    toolkits,
    turn::{self, Input, Ready, fail, stopped},
};
use sakti_protocol::{
    AgentAvailability, AgentConfiguration, AgentDescriptor, AgentModel, AgentOption,
};
use sakti_runtime_contract::prompts::{adapters, tools::NO_SAKTI_TOOLS};
use sakti_runtime_contract::{RunCompletion, RunErrorCode as E, RunFailure};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tokio::{
    sync::{mpsc, watch},
    time::timeout,
};

fn short(s: &Value, limit: usize) -> Option<&str> {
    s.as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= limit && !s.chars().any(char::is_control))
}
pub(in super::super) fn options(v: &Value) -> Result<Vec<&Value>, E> {
    if v.is_null() {
        return Ok(vec![]);
    }
    let opts = v.as_array().filter(|a| a.len() <= 128).ok_or(E::Protocol)?;
    Ok(opts.iter().collect())
}
fn select_entries(opt: &Value) -> Result<Vec<(&str, &Value)>, E> {
    let vals = opt["options"]
        .as_array()
        .filter(|a| a.len() <= 128)
        .ok_or(E::Protocol)?;
    let mut out = Vec::new();
    for item in vals {
        let items = if let Some(g) = item.get("options") {
            g.as_array().ok_or(E::Protocol)?.as_slice()
        } else {
            std::slice::from_ref(item)
        };
        if out.len() + items.len() > 128 {
            return Err(E::Protocol);
        }
        for it in items {
            let val = short(&it["value"], 256).ok_or(E::Protocol)?;
            if out.iter().any(|(id, _)| *id == val) {
                return Err(E::Protocol);
            }
            out.push((val, it));
        }
    }
    Ok(out)
}

pub(in super::super) fn values(opt: &Value) -> Result<Vec<String>, E> {
    Ok(select_entries(opt)?
        .into_iter()
        .map(|(id, _)| id.to_owned())
        .collect())
}
fn model_opt(v: &Value) -> bool {
    v["category"] == "model" || v["id"] == "model"
}
fn allowed_option(id: &str) -> bool {
    matches!(
        id,
        "thinking"
            | "reasoning"
            | "reasoning_effort"
            | "reasoning-effort"
            | "thought_level"
            | "thought-level"
            | "thinking_level"
            | "thinkingLevel"
    )
}
fn descriptor(rec: &Record, new: &Value, opts: &Value) -> Result<AgentDescriptor, E> {
    let mut models = Vec::new();
    let mut fields = Vec::new();
    for opt in options(opts)? {
        if opt["type"] != "select" {
            continue;
        }
        let id = short(&opt["id"], 64).ok_or(E::Protocol)?;
        if model_opt(opt) {
            if !models.is_empty() {
                return Err(E::Protocol);
            }
            models = select_entries(opt)?
                .into_iter()
                .map(|(id, entry)| AgentModel {
                    model_id: id.to_owned(),
                    name: short(&entry["name"], 256).unwrap_or(id).to_owned(),
                })
                .collect();
        } else if allowed_option(id) {
            let choices = values(opt)?;
            if choices.is_empty() || fields.iter().any(|v: &AgentOption| v.option_id == id) {
                return Err(E::Protocol);
            }
            fields.push(AgentOption {
                option_id: id.to_owned(),
                name: short(&opt["name"], 256).unwrap_or(id).into(),
                values: choices,
            });
        }
    }
    if models.is_empty()
        && let Some(old) = new["models"]["availableModels"].as_array()
    {
        if old.len() > 128 {
            return Err(E::Protocol);
        }
        for m in old {
            let id = short(&m["modelId"], 256).ok_or(E::Protocol)?;
            if models.iter().any(|m| m.model_id == id) {
                return Err(E::Protocol);
            }
            models.push(AgentModel {
                model_id: id.into(),
                name: short(&m["name"], 256).unwrap_or(id).into(),
            });
        }
    }
    Ok(AgentDescriptor {
        agent_id: rec.key().into(),
        name: rec.name.clone(),
        availability: AgentAvailability::Available,
        models,
        options: fields,
    })
}
async fn apply(
    rpc: &mut Rpc,
    new: &Value,
    id: &str,
    c: &AgentConfiguration,
    d: &AgentDescriptor,
    custom_model: bool,
) -> Result<(), E> {
    let mut desired = Vec::new();
    if let Some(m) = &c.model {
        if !custom_model && !d.models.iter().any(|a| &a.model_id == m) {
            return Err(E::UnsupportedConfiguration);
        }
        let opts = rpc.options.as_ref().unwrap_or(&Value::Null);
        if let Some(opt) = options(opts)?.into_iter().find(|o| model_opt(o)) {
            desired.push((
                short(&opt["id"], 64).ok_or(E::Protocol)?.to_owned(),
                m.clone(),
            ));
        } else if new["models"]["currentModelId"].as_str() != Some(m.as_str()) {
            rpc.model = None;
            let result = rpc
                .call("session/set_model", json!({"sessionId":id,"modelId":m}))
                .await
                .map_err(|_| E::UnsupportedConfiguration)?;
            if result["currentModelId"].as_str() != Some(m.as_str())
                && rpc.model.as_ref() != Some(m)
            {
                return Err(E::UnsupportedConfiguration);
            }
            if rpc.model.is_none() {
                rpc.model = Some(m.clone());
            }
        }
    }
    for (k, v) in &c.options {
        if !d
            .options
            .iter()
            .any(|o| &o.option_id == k && o.values.contains(v))
        {
            return Err(E::UnsupportedConfiguration);
        }
        desired.push((k.clone(), v.clone()));
    }
    for (key, val) in &desired {
        let current = |rpc: &Rpc| {
            rpc.options
                .as_ref()
                .and_then(Value::as_array)
                .and_then(|a| a.iter().find(|o| o["id"].as_str() == Some(key.as_str())))
                .is_some_and(|o| o["currentValue"].as_str() == Some(val.as_str()))
        };
        if !current(rpc) {
            let result = rpc
                .call(
                    "session/set_config_option",
                    json!({"sessionId":id,"configId":key,"value":val}),
                )
                .await
                .map_err(|_| E::UnsupportedConfiguration)?;
            if let Some(o) = result.get("configOptions") {
                rpc.options = Some(o.clone());
            }
            if !current(rpc) {
                return Err(E::UnsupportedConfiguration);
            }
        }
    }
    if desired.iter().any(|(k, v)| {
        !rpc.options
            .as_ref()
            .and_then(Value::as_array)
            .is_some_and(|a| {
                a.iter()
                    .any(|o| o["id"] == k.as_str() && o["currentValue"] == v.as_str())
            })
    }) {
        return Err(E::UnsupportedConfiguration);
    }
    Ok(())
}
// A subsequent option response can undo an earlier model change. Reject
// ambiguous/dropped values and mode escalation on a newly created or restored
// read-only session. The launcher's deny policy remains mandatory either way.
fn read_only_settings(rpc: &Rpc, config: &AgentConfiguration) -> Result<(), E> {
    let fields = options(rpc.options.as_ref().unwrap_or(&Value::Null))?;
    let mut ids = std::collections::BTreeSet::new();
    let mut models = 0;
    for field in fields {
        let key = short(&field["id"], 64).ok_or(E::Protocol)?;
        if !ids.insert(key) {
            return Err(E::Protocol);
        }
        if (key == "mode" || field["category"] == "mode")
            && matches!(
                field["currentValue"].as_str(),
                Some("auto-approve" | "full-access" | "full_access")
            )
        {
            return Err(E::PolicyUnsupported);
        }
        if model_opt(field) {
            models += 1;
            if models > 1
                || config
                    .model
                    .as_deref()
                    .is_some_and(|v| field["currentValue"] != v)
            {
                return Err(E::UnsupportedConfiguration);
            }
        }
    }
    if let (Some(want), Some(actual)) = (&config.model, &rpc.model)
        && want != actual
    {
        return Err(E::UnsupportedConfiguration);
    }
    Ok(())
}

pub(in super::super) async fn exchange(
    root: &Path,
    cwd: &Path,
    rec: &Record,
    path: &Path,
    input: Option<&Input<'_>>,
    stop: watch::Receiver<bool>,
    shutdown: watch::Receiver<bool>,
) -> Result<Ready, RunFailure> {
    exchange_inner(
        root, cwd, rec, path, input, stop, shutdown, None, None, None,
    )
    .await
}

/// Runs an explicit Code Mode role turn on pinned Mistral Vibe 3.2.1 ACP.
/// Never falls back to legacy ACP `_sakti/tools/*` or a tool-free turn.
#[allow(
    clippy::too_many_arguments,
    reason = "Match the harness exchange entry-point signature"
)]
pub(in super::super) async fn exchange_codemode(
    root: &Path,
    cwd: &Path,
    rec: &Record,
    path: &Path,
    input: &Input<'_>,
    stop: watch::Receiver<bool>,
    shutdown: watch::Receiver<bool>,
    grant: &std::sync::Arc<toolkits::Grant>,
) -> Result<Ready, RunFailure> {
    let pre = |e| fail(e, false);
    if *stop.borrow() || *shutdown.borrow() {
        return Err(pre(E::Cancelled));
    }
    if rec.key() != "mistral-vibe"
        || rec.version != "3.2.1"
        || !grant.is_codemode()
        || !grant.allows_tool("sakti_codemode")
    {
        return Err(pre(E::PolicyUnsupported));
    }
    let cm_role = grant
        .codemode_role()
        .ok_or_else(|| pre(E::PolicyUnsupported))?;
    let native_tools = providers::native_tools::NativeToolsConfig::bundled()
        .map_err(|_| pre(E::PolicyUnsupported))?
        .effective_for_role(cm_role);
    super::super::roles::private_empty(cwd).map_err(pre)?;

    let mut command = tokio::process::Command::new(path);
    command.current_dir(cwd);
    #[cfg(test)]
    if providers::test_peer(path) {
        command.env("SAKTI_TEST_PEER_VERSION", &rec.version);
    }
    if let Some(b) = rec.binary() {
        command.args(&b.args);
    }
    let _ephemeral_home =
        providers::vibe::prepare_codemode(&mut command, root, &native_tools).map_err(pre)?;
    command
        .env_remove("SAKTI_LIFECYCLE")
        .env_remove("SAKTI_LIFECYCLE_SOCKET")
        .env_remove("SAKTI_PI_LIFECYCLE_EXTENSION")
        .env_remove("SAKTI_PI_REVIEW_SCHEMA")
        .env_remove("SAKTI_PI_SUBMISSION_ONLY");
    let native =
        providers::vibe::continuity::Binding::prepare(&mut command, root, rec, path, grant)
            .map_err(pre)?;
    let worker = providers::vibe::worker_session::Binding::prepare(&mut command, root, cwd, grant)
        .map_err(pre)?;
    let bridge =
        providers::vibe::codemode_bridge(&mut command, grant, &native_tools).map_err(pre)?;
    let mut tree = if let Some(op) = grant.worker_operation() {
        let (root, op) = (root.to_owned(), op.to_owned());
        tokio::task::spawn_blocking(move || Tree::required_worker_scope(command, &root, &op))
            .await
            .map_err(|_| pre(E::Unavailable))?
    } else {
        Tree::managed(command, root, None)
    }
    .map_err(pre)?;
    let mut rpc = Rpc::new(
        tree.child.stdin.take().expect("piped stdin"),
        tree.child.stdout.take().expect("piped stdout"),
    );
    bridge.bind(tree.child.id().ok_or_else(|| pre(E::Protocol))?);
    let sent = AtomicBool::new(false);
    let role = input.role;
    let mut finished_binding = None;
    let mut worker_snapshot = None;
    let setup_timeout = Duration::from_secs(if worker.is_some() { 45 } else { 15 });
    let task = async {
        let (session, d, initial_model, account, domain, binding) = timeout(setup_timeout, async {
            tree.verify()?;
            grant
                .worker_gate(Some(tree.child.id().ok_or(E::Protocol)?))
                .await?;
            let init = rpc.initialize().await?;
            let version = init["agentInfo"]["version"].as_str();
            let name = init["agentInfo"]["name"].as_str();
            if name != Some("@mistralai/mistral-vibe") || version != Some(rec.version.as_str()) {
                return Err(E::PolicyUnsupported);
            }
            let auth = rpc.call("_auth/status", json!({})).await?;
            if !auth["configError"].is_null() {
                return Err(E::PolicyUnsupported);
            }
            match auth["authenticated"].as_bool() {
                Some(true) => {}
                Some(false) => return Err(E::AuthRequired),
                None => return Err(E::Protocol),
            }
            let binding = match (&native, init["agentCapabilities"]["loadSession"].as_bool()) {
                (Some(binding), Some(true)) => Some(binding),
                (Some(binding), _) if binding.plan.previous.is_some() => {
                    return Err(E::PolicyUnsupported);
                }
                _ => None,
            };
            let (new, id, account) = if let Some(worker) = &worker {
                let (reply, id, account) = worker
                    .open(grant, &mut rpc, cwd, &init, &auth["customDomain"], &bridge)
                    .await?;
                (reply, id, Some(account))
            } else if let Some(binding) = binding {
                let (reply, id, account) = binding
                    .open(&mut rpc, cwd, &init, &auth["customDomain"], &bridge)
                    .await?;
                (reply, id, Some(account))
            } else {
                let reply = rpc
                    .call("session/new", json!({"cwd":cwd,"mcpServers":[]}))
                    .await?;
                let id = short(&reply["sessionId"], 256)
                    .ok_or(E::Protocol)?
                    .to_owned();
                (reply, id, None)
            };
            rpc.session_id = Some(id.clone());
            rpc.options = new.get("configOptions").cloned();
            let initial_model = short(&new["models"]["currentModelId"], 256).map(str::to_owned);
            let d = descriptor(rec, &new, &new["configOptions"])?;
            let custom = crate::agents::model_preferences::is_custom_at(
                root,
                rec.key(),
                input.config.model.as_deref(),
            )
            .await;
            apply(&mut rpc, &new, &id, input.config, &d, custom).await?;
            read_only_settings(&rpc, input.config)?;
            Ok::<_, E>((
                id,
                d,
                initial_model,
                account,
                auth["customDomain"].clone(),
                binding,
            ))
        })
        .await
        .map_err(|_| E::Timeout)??;

        // ACP may publish a configuration update after selection. The checkpoint
        // belongs to the exact chosen configuration, not just the session UUID.
        let confirm_options = |rpc: &Rpc| -> Result<(), E> {
            let opts = options(rpc.options.as_ref().unwrap_or(&Value::Null))?;
            if input.config.options.iter().any(|(key, val)| {
                !opts.iter().any(|opt| {
                    opt["id"].as_str() == Some(key.as_str())
                        && opt["currentValue"].as_str() == Some(val.as_str())
                })
            }) {
                return Err(E::UnsupportedConfiguration);
            }
            read_only_settings(rpc, input.config)
        };
        // Unbound Vibe can use an isolated one-shot session, but all review
        // payloads still use the same escaped data envelope. A selected
        // checkpoint may never fall through to a different conversation.
        let delivery_plan = if let Some(b) = binding {
            Some((b.delivery, b.plan))
        } else if grant.review_session().is_some() {
            let (_, plan) = grant.native_plan().ok_or(E::PolicyUnsupported)?;
            let delivery = plan.delivery.ok_or(E::PolicyUnsupported)?;
            if plan.previous.is_some()
                || delivery != crate::plan::native::InstructionDelivery::FallbackInitial
            {
                return Err(E::PolicyUnsupported);
            }
            Some((delivery, plan))
        } else {
            None
        };
        let rendered = delivery_plan
            .map(|(delivery, plan)| {
                providers::vibe::continuity::render(
                    &input.prompt,
                    delivery,
                    plan.turn_context.as_deref(),
                )
            })
            .transpose()?;
        tree.verify()?;
        if !bridge.ready() {
            return Err(E::PolicyUnsupported);
        }
        super::super::roles::private_empty(cwd)?;
        let model = options(rpc.options.as_ref().unwrap_or(&Value::Null))
            .unwrap_or_default()
            .into_iter()
            .find(|option| model_opt(option))
            .and_then(|option| short(&option["currentValue"], 256))
            .or(rpc.model.as_deref())
            .or(initial_model.as_deref())
            .map(str::to_owned);
        if let Some(binding) = binding {
            confirm_options(&rpc)?;
            let current = model.as_deref().ok_or(E::UnsupportedConfiguration)?;
            if binding
                .plan
                .previous
                .as_deref()
                .is_some_and(|saved| saved.effective_model.as_deref() != Some(current))
            {
                return Err(E::UnsupportedConfiguration);
            }
        }
        let worker_prompt = if let Some(worker) = &worker {
            confirm_options(&rpc)?;
            let model = model.as_deref().ok_or(E::UnsupportedConfiguration)?;
            let opts = options(rpc.options.as_ref().unwrap_or(&Value::Null))?;
            let thinking = opts
                .iter()
                .find(|opt| opt["id"] == "thinking")
                .and_then(|opt| opt["currentValue"].as_str())
                .ok_or(E::UnsupportedConfiguration)?;
            let prompt = worker
                .message(grant, &session, model, thinking, &input.prompt)
                .await?;
            worker_snapshot = Some((
                session.clone(),
                model.to_owned(),
                account.clone().ok_or(E::AuthRequired)?,
            ));
            Some(prompt)
        } else {
            None
        };
        // An adapter without loadSession still receives the pinned turn facts
        // in its fresh session. Leave the separate history and user blocks intact.
        let fallback_prompt = if worker_prompt.is_none()
            && rendered.is_none()
            && let Some((_, plan)) = grant.native_plan()
            && let Some(context) = &plan.turn_context
        {
            let mut blocks = input.prompt.clone();
            let standing = blocks[0]["text"].as_str().ok_or(E::Protocol)?;
            let context = providers::vibe::continuity::turn_context_block(context)?;
            blocks[0]["text"] = json!(format!("{standing}\n\n{context}"));
            Some(blocks)
        } else {
            None
        };
        let prompt = worker_prompt
            .as_ref()
            .or_else(|| rendered.as_ref().map(|r| &r.blocks))
            .or(fallback_prompt.as_ref())
            .unwrap_or(&input.prompt);
        let params = json!({"sessionId":session,"prompt":prompt});
        if serde_json::to_vec(&params).map_err(|_| E::Protocol)?.len() > 256 * 1024 {
            return Err(E::ReplyTooLarge);
        }
        if !grant.private_instructions() {
            if let (Some((delivery, plan)), Some(rendered)) = (delivery_plan, &rendered) {
                input
                    .record_continuity(
                        root,
                        prompt,
                        model.as_deref(),
                        input.prompt[0]["text"].as_str(),
                        delivery,
                        plan.refresh_reason.as_deref(),
                        rendered.transition,
                    )
                    .await;
            } else {
                input.record(root, prompt, model.as_deref()).await;
            }
        }
        rpc.usage = None;
        // Set BEFORE the first prompt byte can reach the process.
        grant.confirm_index().await?;
        grant.worker_gate(None).await?;
        if (binding.is_some() || grant.review_session().is_some()) && !grant.active().await {
            return Err(E::PolicyUnsupported);
        }
        grant.bind_approval_session(&session);
        sent.store(true, Ordering::Release);
        bridge.arm();
        rpc.trace = input.trace(root, Some(grant));
        let id = rpc.start("session/prompt", params).await?;
        // ACP has no prompt ACK distinct from output/final result. A flushed request
        // is possibly dispatched but is not an accepted Captain handoff.
        let mut accepted = grant
            .native_plan()
            .is_none_or(|(_, plan)| plan.delivery.is_none());
        if accepted {
            // Preserve the legacy non-continuity route until explicitly enrolled.
            grant
                .accepted_notifications()
                .await
                .map_err(|_| E::Protocol)?;
        }
        let stream_text = !matches!(role, Some(super::super::roles::Route::Verify));
        let frame_timeout = Duration::from_secs(630);
        let mut total = 0;
        let mut nonblank = false;
        // ACP names no assistant-message boundary. Text emitted before the last
        // tool call is narration; only the text after it can be the final report.
        let mut final_segment = String::new();
        let mut tool_mark = rpc.tool_updates;
        loop {
            match toolkits::active_timeout(frame_timeout, rpc.next(id))
                .await
                .map_err(|_| E::Timeout)??
            {
                Frame::Text(t) => {
                    if !accepted && !t.is_empty() {
                        grant
                            .accepted_notifications()
                            .await
                            .map_err(|_| E::Protocol)?;
                        // Discard initial/load occupancy or a sample from preparation.
                        rpc.usage = None;
                        accepted = true;
                    }
                    total += t.len();
                    if total > 32768 {
                        return Err(E::ReplyTooLarge);
                    }
                    nonblank |= !t.trim().is_empty();
                    if rpc.tool_updates != tool_mark {
                        tool_mark = rpc.tool_updates;
                        final_segment.clear();
                    }
                    final_segment.push_str(&t);
                    if stream_text && !t.is_empty() {
                        crate::harnesses::turn::emit_text(input.tx, t)
                            .await
                            .map_err(|_| E::Protocol)?;
                    }
                }
                Frame::Result(v) => {
                    if v["stopReason"] != "end_turn" {
                        return Err(E::Protocol);
                    }
                    let tool_ran = bridge.called_codemode() || bridge.has_submission().await;
                    if !nonblank && !tool_ran {
                        return Err(E::Protocol);
                    }
                    if !accepted {
                        grant
                            .accepted_notifications()
                            .await
                            .map_err(|_| E::Protocol)?;
                    }
                    bridge.finish().await;
                    if grant.snapshot_rejected() {
                        return Err(E::Protocol);
                    }
                    // The prompt ended this turn successfully; publish the boundary
                    // evidence now so an interrupted turn never claims a report. Text
                    // that a later tool call superseded is narration, never a report.
                    let settled_text = (rpc.tool_updates == tool_mark
                        && !final_segment.trim().is_empty())
                    .then(|| std::mem::take(&mut final_segment));
                    if let Some(final_message) = settled_text
                        && let Some((_, plan)) = grant.native_plan()
                    {
                        let _ = plan.final_message.set(final_message);
                    }
                    break;
                }
                Frame::Other => {
                    if binding.is_some() || worker.is_some() {
                        confirm_options(&rpc)?;
                    } else if matches!(role, Some(super::super::roles::Route::Verify)) {
                        read_only_settings(&rpc, input.config)?;
                    }
                }
            }
        }
        if let (Some(binding), Some(account)) = (binding, account) {
            let model = model.ok_or(E::UnsupportedConfiguration)?;
            confirm_options(&rpc)?;
            let actual = options(rpc.options.as_ref().unwrap_or(&Value::Null))?
                .into_iter()
                .find(|o| model_opt(o))
                .and_then(|o| short(&o["currentValue"], 256))
                .or(rpc.model.as_deref())
                .or(initial_model.as_deref());
            if actual != Some(model.as_str())
                || rpc.model.as_deref().is_some_and(|m| m != model.as_str())
            {
                return Err(E::UnsupportedConfiguration);
            }
            let usage = rpc.usage.clone();
            if binding.account(&mut rpc, &session, &domain).await? != account {
                return Err(E::AuthRequired);
            }
            rpc.call("session/close", json!({"sessionId":session}))
                .await?;
            finished_binding = Some((session.clone(), model, account, usage));
        }
        Ok(Ready {
            descriptor: d,
            completion: Some(RunCompletion {
                provider_session_id: Some(session),
            }),
        })
    };
    let result = tokio::select! {
        biased;
        _ = stopped(stop) => Err(E::Cancelled),
        _ = stopped(shutdown) => Err(E::Cancelled),
        r = grant.with_clock(turn::run_with_budget(role, 660, task)) => r,
    };
    let was_sent = sent.load(Ordering::Acquire);
    if was_sent {
        grant.revoke();
    }
    drop(bridge);
    if matches!(result, Err(E::Cancelled) | Err(E::Timeout)) {
        rpc.cancel().await;
    }
    if was_sent && let (Some((operation, _)), Some(usage)) = (input.capture, rpc.usage.take()) {
        crate::db::conversation_context::usage(root, operation, usage).await;
    }
    drop(rpc);
    if let Err(e) = tree.reap().await {
        grant.worker_reap_failed().await;
        return Err(fail(e, was_sent));
    }
    drop(_ephemeral_home);
    if was_sent && let (Some(worker), Some((id, model, account))) = (worker, worker_snapshot) {
        let saved = worker.save(cwd, &id, model, account);
        if let Err(code) = saved {
            tracing::debug!(event = "vibe_worker_checkpoint_unavailable", ?code);
            if result.is_ok() {
                return Err(fail(code, was_sent));
            }
        }
    }
    let result = result.map_err(|e| fail(e, was_sent))?;
    if let (Some(binding), Some((session, model, account, usage))) = (native, finished_binding) {
        binding
            .persist(cwd, &session, &model, account, usage.as_ref())
            .map_err(|e| fail(e, was_sent))?;
    }
    Ok(result)
}

#[allow(
    dead_code,
    reason = "Worker signals are consumed outside the read-only adapter"
)]
pub(crate) enum WorkerSignal {
    Native(crate::worker_execution::native_resume::Negotiation),
    Launched(u32, tokio::sync::oneshot::Sender<()>),
    Dispatch(tokio::sync::oneshot::Sender<()>),
    Text(String),
    ReapFailed,
}

#[allow(
    clippy::too_many_arguments,
    reason = "Preserve the existing read-only adapter signature"
)]
pub(in super::super) async fn exchange_inner(
    root: &Path,
    cwd: &Path,
    rec: &Record,
    path: &Path,
    input: Option<&Input<'_>>,
    stop: watch::Receiver<bool>,
    shutdown: watch::Receiver<bool>,
    worker: Option<(&mpsc::Sender<WorkerSignal>, &str)>,
    tools: Option<&std::sync::Arc<toolkits::Grant>>,
    staged: Option<&super::super::installation::Active>,
) -> Result<Ready, RunFailure> {
    let pre = |e| fail(e, false);
    if *stop.borrow() || *shutdown.borrow() {
        return Err(pre(E::Cancelled));
    }
    let (mut command, profile) = launch::command(root, cwd, rec, path).map_err(pre)?;
    let role = input.and_then(|input| input.role);
    let reviewing = matches!(role, Some(super::super::roles::Route::Verify));
    if role.is_some() && (worker.is_some() || staged.is_some())
        || tools.is_some_and(|grant| grant.is_snapshot() != reviewing)
    {
        return Err(pre(E::PolicyUnsupported));
    }
    // A legacy review without an exact live reviewer binding gets the
    // original tool-free route. Never install a process capability for it.
    let tools = match tools {
        Some(grant) if reviewing && !grant.active().await => None,
        other => other,
    };
    // Discovery uses a single eligible private definition to bootstrap a
    // configured-only Pi installation. The actual launch loads only the
    // explicitly requested model and validates its own inventory again.
    let probe_model = (input.is_none() && rec.key() == "pi")
        .then(|| super::super::pi_configured::inventory().into_iter().next())
        .flatten();
    let model = input
        .and_then(|input| input.config.model.as_deref())
        .or_else(|| probe_model.as_ref().map(|m| m.model_id.as_str()));
    let native = tools.and_then(|grant| grant.native_plan());
    let pi_guard = providers::pi::guard(
        &mut command,
        root,
        cwd,
        rec,
        path,
        staged,
        (model, native.map(|(_, plan)| plan)),
    )
    .map_err(pre)?;
    if role.is_some() && rec.key() == "pi" && pi_guard.is_none() {
        return Err(pre(E::PolicyUnsupported));
    }
    let resume = native.and_then(|(_, plan)| plan.previous.as_deref());
    let vibe_guard = if native.is_some() {
        providers::vibe::plan::prepare(&mut command, root, rec, path).map_err(pre)?
    } else {
        None
    };
    if resume.is_some_and(|saved| saved.vibe_session.is_some()) && vibe_guard.is_none() {
        return Err(pre(E::AuthRequired));
    }
    if resume.is_some_and(|saved| saved.vibe_session.is_none()) && pi_guard.is_none() {
        return Err(pre(E::PolicyUnsupported));
    }
    let runtime = if let Some(guard) = &pi_guard {
        Some(guard.runtime.clone())
    } else if vibe_guard.is_some() {
        Some(super::super::roles::runtime(rec, &[path]).map_err(pre)?)
    } else {
        None
    };
    if let Some(pinned) = resume.and_then(|prior| prior.runtime.as_ref())
        && runtime.as_ref() != Some(pinned)
    {
        return Err(pre(E::PolicyUnsupported));
    }
    let worker_tools = if let (Some((_, op)), Some(input)) = (worker, input) {
        toolkits::worker(root, cwd, op)
            .await
            .filter(|g| g.worker_matches(input.config))
    } else {
        None
    };
    let tools = tools.or(worker_tools.as_ref());
    command
        .env_remove("SAKTI_LIFECYCLE")
        .env_remove("SAKTI_LIFECYCLE_SOCKET")
        .env_remove("SAKTI_PI_LIFECYCLE_EXTENSION")
        .env_remove("SAKTI_PI_REVIEW_SCHEMA")
        .env_remove("SAKTI_PI_SUBMISSION_ONLY");
    let mut lifecycle = None;
    if (pi_guard.is_some() || worker.is_some())
        && let Some(grant) = tools
    {
        lifecycle = toolkits::mcp::Bridge::prepare(&mut command, grant).ok();
    }
    if profile == providers::Profile::RestrictedVibe
        && rec.version == "3.2.1"
        && worker.is_none()
        && let Some(grant) = tools
    {
        lifecycle = Some(
            toolkits::mcp::Bridge::prepare_vibe(&mut command, grant)
                .map_err(|_| pre(E::Unavailable))?,
        );
    }
    let mut mcp_server = None;
    let mut command_grant = None;
    if worker.is_some() {
        if profile != providers::Profile::RestrictedVibe {
            return Err(pre(E::PolicyUnsupported));
        }
        // Keep the restrictive home and its config untouched. Only this fresh Worker
        // home and this single command lose the read-only tool filters.
        let home = root
            .join("harnesses/worker-homes")
            .join(uuid::Uuid::new_v4().to_string());
        super::super::disk::directory(&home).map_err(|_| pre(E::Unavailable))?;
        providers::vibe::worker_profile(&home).map_err(pre)?;
        command
            .env("VIBE_HOME", &home)
            .env_remove("VIBE_DISABLED_TOOLS")
            .env_remove("VIBE_ENABLED_TOOLS");
        mcp_server = codedb_vibe::prepare(&mut command, &home, root, cwd, &rec.version);
        if mcp_server.is_none()
            && let Some((_, operation)) = worker
        {
            command_grant = super::super::vibe_codedb_command::prepare(
                &mut command,
                &home,
                root,
                cwd,
                operation,
                false,
            )
            .await;
            if command_grant.is_some() {
                providers::vibe::codedb_launcher(&mut command, &home).map_err(pre)?;
            }
        }
        #[cfg(target_os = "linux")]
        {
            let parent = std::process::id();
            // SAFETY: only async-signal-safe Linux syscalls between fork and exec.
            unsafe {
                command.pre_exec(move || {
                    if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0
                        || libc::getppid() as u32 != parent
                    {
                        return Err(std::io::Error::from_raw_os_error(libc::ECANCELED));
                    }
                    Ok(())
                });
            }
        }
    }
    let mut tree = Tree::managed(command, root, worker.map(|(_, op)| op)).map_err(pre)?;
    let worker = worker.map(|(tx, _)| tx);
    let mut rpc = Rpc::new(
        tree.child.stdin.take().expect("piped stdin"),
        tree.child.stdout.take().expect("piped stdout"),
    );
    let launch_id = tree.child.id();
    if let (Some(bridge), Some(pid)) = (&lifecycle, launch_id) {
        bridge.bind(pid);
    }
    let sent = AtomicBool::new(false);
    let mut vibe_binding = None;
    let task = async {
        let (session, d, negotiated, initial_model) = timeout(Duration::from_secs(15), async {
            tree.verify()?;
            if let Some(tx) = worker {
                let (ack, accepted) = tokio::sync::oneshot::channel();
                tx.send(WorkerSignal::Launched(launch_id.ok_or(E::Protocol)?, ack))
                    .await
                    .map_err(|_| E::Cancelled)?;
                accepted.await.map_err(|_| E::Cancelled)?;
            }
            tree.verify()?;
            let init = rpc.initialize().await?;
            let version = init["agentInfo"]["version"].as_str();
            if version != Some(rec.version.as_str()) {
                return Err(E::Protocol);
            }
            let name = init["agentInfo"]["name"].as_str();
            if worker.is_some() {
                if rec.key() != "mistral-vibe"
                    || name != Some("@mistralai/mistral-vibe")
                    || version != Some("3.2.1")
                {
                    return Err(E::PolicyUnsupported);
                }
            } else if pi_guard.is_none()
                && !providers::enforces_no_tools(profile, rec.key(), name, version, path)
            {
                return Err(E::PolicyUnsupported);
            }
            let mut vibe_domain = Value::Null;
            if profile == providers::Profile::RestrictedVibe {
                let auth = rpc.call("_auth/status", json!({})).await?;
                if !auth["configError"].is_null() {
                    return Err(E::PolicyUnsupported);
                }
                match auth["authenticated"].as_bool() {
                    Some(true) => {}
                    Some(false) => return Err(E::AuthRequired),
                    None => return Err(E::Protocol),
                }
                vibe_domain = auth["customDomain"].clone();
            }
            let servers: Vec<_> = mcp_server.iter().collect();
            let vibe_account = if let Some(guard) = &vibe_guard
                && init["agentCapabilities"]["loadSession"] == true
            {
                let probe = rpc
                    .call("session/new", json!({"cwd":cwd,"mcpServers":[]}))
                    .await?;
                let id = short(&probe["sessionId"], 256)
                    .ok_or(E::Protocol)?
                    .to_owned();
                rpc.session_id = Some(id.clone());
                let account = rpc
                    .call("_identity/read", json!({"sessionId":id}))
                    .await
                    .and_then(|identity| providers::vibe::plan::identity(&identity, &vibe_domain));
                if let Some(saved) = resume {
                    if account.as_ref().ok() != Some(&saved.profile) {
                        return Err(E::AuthRequired);
                    }
                    rpc.call("session/close", json!({"sessionId":id})).await?;
                    guard.restore(cwd, saved)?;
                }
                Some((probe, id, account.ok()))
            } else {
                None
            };
            let mut vibe_identity = None;
            let vibe_opened = vibe_account.map(|(new, id, account)| {
                vibe_identity = account;
                (new, id)
            });
            let (new, id) = if let Some(resume) = resume {
                if init["agentCapabilities"]["loadSession"] != true {
                    return Err(E::PolicyUnsupported);
                }
                let id = resume.session_id.clone();
                rpc.session_id = Some(id.clone());
                let loaded = rpc
                    .call(
                        "session/load",
                        json!({
                            "sessionId":id,"cwd":cwd,"mcpServers":servers,
                        }),
                    )
                    .await?;
                if loaded
                    .get("sessionId")
                    .is_some_and(|value| value.as_str() != Some(id.as_str()))
                    || loaded
                        .get("cwd")
                        .is_some_and(|value| value.as_str() != cwd.to_str())
                {
                    return Err(E::PolicyUnsupported);
                }
                (loaded, id)
            } else if let Some(opened) = vibe_opened {
                opened
            } else {
                let new = rpc
                    .call("session/new", json!({"cwd":cwd,"mcpServers":servers}))
                    .await?;
                let id = short(&new["sessionId"], 256).ok_or(E::Protocol)?.to_owned();
                (new, id)
            };
            rpc.session_id = Some(id.clone());
            rpc.options = new.get("configOptions").cloned();
            let initial_model = short(&new["models"]["currentModelId"], 256).map(str::to_owned);
            if pi_guard
                .as_ref()
                .is_some_and(|g| !g.used(lifecycle.is_some()))
            {
                return Err(E::PolicyUnsupported);
            }
            if worker.is_some() {
                providers::vibe::full_access(&mut rpc, &id).await?;
            }
            let d = descriptor(rec, &new, &new["configOptions"])?;
            if let Some(i) = input {
                let custom = crate::agents::model_preferences::is_custom_at(
                    root,
                    rec.key(),
                    i.config.model.as_deref(),
                )
                .await;
                apply(&mut rpc, &new, &id, i.config, &d, custom).await?;
                if role.is_some() {
                    read_only_settings(&rpc, i.config)?;
                }
                if worker.is_some()
                    && !rpc
                        .options
                        .as_ref()
                        .and_then(Value::as_array)
                        .is_some_and(|opts| {
                            opts.iter()
                                .any(|o| o["id"] == "mode" && o["currentValue"] == "auto-approve")
                        })
                {
                    return Err(E::PolicyUnsupported);
                }
            }
            if let Some(account) = vibe_identity
                && let Some((selection, _)) = native
            {
                let model = options(rpc.options.as_ref().unwrap_or(&Value::Null))?
                    .into_iter()
                    .find(|option| model_opt(option))
                    .and_then(|option| short(&option["currentValue"], 256))
                    .or_else(|| short(&new["models"]["currentModelId"], 256))
                    .ok_or(E::Protocol)?;
                let mut selection = selection.clone();
                selection.configuration.model = Some(model.to_owned());
                vibe_binding = Some((selection, account));
            }
            // A generic lifecycle peer is not evidence that an independent
            // review can isolate this one operation. Legacy/stock peers stay
            // tool-free. Pi separately attests its exact direct activation.
            let capability = &init["agentCapabilities"]["_meta"];
            let negotiated = profile == providers::Profile::RestrictedVibe
                && capability["saktiTools"] == 1
                && (!reviewing || capability["saktiVerifySnapshot"] == 1);
            Ok::<_, E>((id, d, negotiated, initial_model))
        })
        .await
        .map_err(|_| E::Timeout)??;
        let Some(input) = input else {
            return Ok(Ready {
                descriptor: d,
                completion: None,
            });
        };
        let mut params = json!({"sessionId":session,"prompt":input.prompt});
        if mcp_server.is_some() {
            let text = params["prompt"][0]["text"].as_str().ok_or(E::Protocol)?;
            params["prompt"][0]["text"] = Value::String(codedb_vibe::guided(text));
        }
        if !negotiated && worker.is_some() && lifecycle.is_some() {
            let mut hint = String::from(adapters::ACP_LIFECYCLE);
            if let Some(skills) = tools.and_then(|grant| grant.command_skill_hint()) {
                hint.push('\n');
                hint.push_str(&skills);
            }
            params["prompt"]
                .as_array_mut()
                .ok_or(E::Protocol)?
                .push(json!({"type":"text","text":hint}));
        }
        if let Some(grant) = &command_grant {
            let text = params["prompt"][0]["text"].as_str().ok_or(E::Protocol)?;
            let hint = grant.guidance();
            if hint.len() > 2048 {
                return Err(E::Protocol);
            }
            params["prompt"][0]["text"] = json!(format!("{text}\n{hint}"));
        }
        tree.verify()?;
        if let Some(tx) = worker {
            let (ack, accepted) = tokio::sync::oneshot::channel();
            tx.send(WorkerSignal::Dispatch(ack))
                .await
                .map_err(|_| E::Cancelled)?;
            accepted.await.map_err(|_| E::Cancelled)?;
        }
        tree.verify()?;
        if let Some(grant) = &command_grant {
            grant.arm();
        }
        // Pick one transport before dispatch. A delayed MCP registration
        // cannot turn a structured fallback into a negotiated turn.
        if negotiated || (worker.is_none() && !lifecycle.as_ref().is_some_and(|b| b.ready())) {
            drop(lifecycle.take());
        }
        if negotiated && let Some(grant) = tools {
            let text = params["prompt"][0]["text"].as_str().ok_or(E::Protocol)?;
            params["prompt"][0]["text"] = json!(format!("{}\n\n{text}", grant.guidance()));
            rpc.tools = Some(toolkits::Session::start(grant, &session, &mut params));
        } else if let Some(bridge) = &lifecycle
            && (worker.is_some() || bridge.ready())
            && let Some(grant) = tools
        {
            let hints = grant.guidance();
            if hints.len() > 32768 {
                return Err(E::Protocol);
            }
            if profile == providers::Profile::RestrictedVibe && worker.is_none() {
                let text = params["prompt"][0]["text"].as_str().ok_or(E::Protocol)?;
                params["prompt"][0]["text"] = json!(format!(
                    "{text}\n\n{hints}\nUse the offered Sakti tools for this turn. The Vibe profile denies local file and shell actions."
                ));
            } else {
                params["prompt"]
                    .as_array_mut()
                    .ok_or(E::Protocol)?
                    .push(json!({"type":"text","text":hints}));
            }
        } else if tools.is_some() {
            tracing::debug!(
                event = "lifecycle_tools_unavailable",
                provider = rec.key(),
                fallback = "same_turn"
            );
        }
        if rpc.tools.is_none() && (lifecycle.is_none() || tools.is_none()) {
            let text = params["prompt"][0]["text"].as_str().ok_or(E::Protocol)?;
            params["prompt"][0]["text"] = json!(format!("{}\n\n{text}", NO_SAKTI_TOOLS));
        }
        if serde_json::to_vec(&params).map_err(|_| E::Protocol)?.len() > 256 * 1024 {
            return Err(E::ReplyTooLarge);
        }
        if role.is_some() {
            super::super::roles::private_empty(cwd)?;
        }
        let model = options(rpc.options.as_ref().unwrap_or(&Value::Null))
            .unwrap_or_default()
            .into_iter()
            .find(|option| model_opt(option))
            .and_then(|option| short(&option["currentValue"], 256))
            .or(rpc.model.as_deref())
            .or(initial_model.as_deref());
        input.record(root, &params["prompt"], model).await;
        rpc.usage = None;
        // Set BEFORE the first prompt byte can reach the process.
        sent.store(true, Ordering::Release);
        if let Some(bridge) = &lifecycle {
            if let Some(grant) = tools {
                grant.bind_approval_session(&session);
            }
            bridge.arm();
        }
        if rec.key() == "mistral-vibe" {
            rpc.trace = input.trace(root, tools.map(std::sync::Arc::as_ref));
        }
        let id = rpc.start("session/prompt", params).await?;
        // Tool calls are handled inside rpc.next. Explore can wait for a
        // child turn before the parent emits another frame.
        let frame_timeout =
            if tools.is_some_and(|grant| rec.key() == "pi" || grant.allows_tool("explore")) {
                Duration::from_secs(180)
            } else {
                Duration::from_secs(45)
            };
        let mut total = 0;
        let mut nonblank = false;
        loop {
            match timeout(frame_timeout, rpc.next(id))
                .await
                .map_err(|_| E::Timeout)??
            {
                Frame::Text(t) => {
                    total += t.len();
                    if total > 32768 {
                        return Err(E::ReplyTooLarge);
                    }
                    nonblank |= !t.trim().is_empty();
                    if let Some(tx) = worker {
                        tx.send(WorkerSignal::Text(t))
                            .await
                            .map_err(|_| E::Protocol)?;
                    } else if !t.is_empty() {
                        crate::harnesses::turn::emit_text(input.tx, t)
                            .await
                            .map_err(|_| E::Protocol)?;
                    }
                }
                Frame::Result(v) => {
                    let submitted = rpc
                        .tools
                        .as_ref()
                        .is_some_and(toolkits::Session::has_submission);
                    if v["stopReason"] != "end_turn" {
                        return Err(E::Protocol);
                    }
                    let vibe_submitted = if !nonblank
                        && !submitted
                        && profile == providers::Profile::RestrictedVibe
                        && worker.is_none()
                        && let Some(bridge) = &lifecycle
                    {
                        bridge.has_submission().await
                    } else {
                        false
                    };
                    if !nonblank && !submitted && !vibe_submitted {
                        return Err(E::Protocol);
                    }
                    let report = if let Some(tools) = rpc.tools.take() {
                        tools.finish().await
                    } else if let Some(bridge) = &lifecycle {
                        bridge.finish().await
                    } else {
                        None
                    };
                    if tools.is_some_and(|grant| grant.snapshot_rejected()) {
                        // Malformed or stale read attempts never reach the
                        // reader; do not let a textual pass conceal them.
                        return Err(E::Protocol);
                    }
                    if let (Some(tx), Some(report)) = (worker, report) {
                        if total.saturating_add(report.len()) > 32768 {
                            return Err(E::ReplyTooLarge);
                        }
                        tx.send(WorkerSignal::Text(report))
                            .await
                            .map_err(|_| E::Protocol)?;
                    }
                    break;
                }
                Frame::Other => {
                    // Do not attribute an answer to the queued Kei model if
                    // the bridge announces a different model mid-review.
                    if matches!(role, Some(super::super::roles::Route::Verify)) && rec.key() == "pi"
                    {
                        read_only_settings(&rpc, input.config)?;
                    }
                }
            }
        }
        if vibe_binding.is_some() {
            rpc.call("session/close", json!({"sessionId":session}))
                .await?;
        }
        Ok(Ready {
            descriptor: d,
            completion: Some(RunCompletion {
                provider_session_id: Some(session),
            }),
        })
    };
    let result = tokio::select! {biased; _=stopped(stop)=>Err(E::Cancelled),_=stopped(shutdown)=>Err(E::Cancelled),
    r=timeout(Duration::from_secs(180),task)=>r.unwrap_or(Err(E::Timeout))};
    if sent.load(Ordering::Acquire)
        && let Some(grant) = tools
    {
        grant.revoke();
    }
    drop(lifecycle);
    if matches!(result, Err(E::Cancelled) | Err(E::Timeout)) {
        rpc.cancel().await;
    }
    if sent.load(Ordering::Acquire)
        && let (Some((operation, _)), Some(usage)) =
            (input.and_then(|input| input.capture), rpc.usage.take())
    {
        crate::db::conversation_context::usage(root, operation, usage).await;
    }
    drop(rpc);
    if let Some(grant) = command_grant {
        grant.close().await;
    }
    let was_sent = sent.load(Ordering::Acquire);
    if let Some(tx) = worker {
        if !matches!(
            timeout(Duration::from_secs(5), tree.reap()).await,
            Ok(Ok(()))
        ) {
            let _ = tx.send(WorkerSignal::ReapFailed).await;
            return Err(fail(E::Protocol, was_sent));
        }
    } else {
        tree.reap().await.map_err(|e| fail(e, was_sent))?;
    }
    let ready = result.map_err(|e| fail(e, was_sent))?;
    if let (Some((_, plan)), Some(guard), Some((selection, account)), Some(id)) = (
        native,
        vibe_guard.as_ref(),
        vibe_binding,
        ready
            .completion
            .as_ref()
            .and_then(|value| value.provider_session_id.as_deref()),
    ) {
        let mut checkpoint = guard
            .checkpoint(cwd, id, selection, account)
            .map_err(|e| fail(e, was_sent))?;
        checkpoint.runtime = runtime;
        plan.completed
            .set(checkpoint)
            .map_err(|_| fail(E::Protocol, was_sent))?;
    }
    if let (Some((selection, plan)), Some(guard), Some(id)) = (
        native,
        pi_guard.as_ref(),
        ready
            .completion
            .as_ref()
            .and_then(|value| value.provider_session_id.as_deref()),
    ) && let Some(checkpoint) = guard
        .checkpoint(cwd, id, selection)
        .map_err(|e| fail(e, was_sent))?
    {
        plan.completed
            .set(checkpoint)
            .map_err(|_| fail(E::Protocol, was_sent))?;
    }
    Ok(ready)
}
