use super::{
    acp::{Frame, Rpc},
    launch,
    process::Tree,
    providers,
    registry::Record,
    toolkits,
    worker_rpc::codedb_vibe,
};
use sakti_protocol::{
    AgentAvailability, AgentConfiguration, AgentDescriptor, AgentModel, AgentOption,
};
use sakti_runtime_contract::{
    DispatchState as D, RunCompletion, RunErrorCode as E, RunEvent, RunFailure, RunPurpose,
    RunRequest,
};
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

pub(super) async fn stopped(mut rx: watch::Receiver<bool>) {
    loop {
        if *rx.borrow_and_update() {
            return;
        }
        if rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}
pub(super) fn fail(code: E, sent: bool) -> RunFailure {
    RunFailure {
        code,
        dispatch: if sent {
            D::Dispatched
        } else {
            D::NotDispatched
        },
    }
}
pub(super) fn text_input(r: &RunRequest, root: &Path) -> Result<Value, E> {
    if r.data_dir != root
        || !r.cwd.is_absolute()
        || !r.cwd.is_dir()
        || !r.cwd.canonicalize().is_ok_and(|p| {
            p.starts_with(root)
                && p != root
                && !p.components().any(|c| c.as_os_str() == "worktrees")
        })
    {
        return Err(E::UnsupportedConfiguration);
    }
    let id = uuid::Uuid::parse_str(&r.attempt_id)
        .ok()
        .filter(|id| id.get_version_num() == 4 && id.get_variant() == uuid::Variant::RFC4122);
    let c = &r.selection.configuration;
    if id.is_none()
        || r.attempt_id.len() != 36
        || c.agent_id.len() > 64
        || c.options.len() > 32
        || c.model
            .as_ref()
            .is_some_and(|v| v.trim().is_empty() || v.len() > 256)
        || c.options.iter().any(|(k, v)| {
            k.trim().is_empty() || v.trim().is_empty() || k.len() > 64 || v.len() > 256
        })
        || r.selection.profile_id.as_ref().is_some_and(|s| {
            s.len() != 36
                || !uuid::Uuid::parse_str(s).is_ok_and(|id| {
                    id.get_version_num() == 4 && id.get_variant() == uuid::Variant::RFC4122
                })
        })
    {
        return Err(E::UnsupportedConfiguration);
    }
    let lim = if matches!(
        r.purpose,
        RunPurpose::Proposal | RunPurpose::SpecificationDraft
    ) {
        32768
    } else {
        8192
    };
    if r.instructions.len() > 128 * 1024
        || r.prompt.is_empty()
        || r.prompt.len() > lim
        || r.history.len() > 32768
        || r.history
            .iter()
            .try_fold(0usize, |n, t| {
                n.checked_add(t.user.len())?.checked_add(t.assistant.len())
            })
            .is_none_or(|n| n > 65536)
    {
        return Err(E::UnsupportedConfiguration);
    }
    let history = r
        .history
        .iter()
        .map(|t| json!({"user":t.user,"assistant":t.assistant}))
        .collect::<Vec<_>>();
    // Prefix literal user input so leading slash commands cannot enter a provider's command UI.
    let payload = json!([{"type":"text","text":r.instructions},{"type":"text","text":format!("Completed Host exchanges (JSON): {}",json!(history))},
        {"type":"text","text":format!("Current user message (JSON string): {}",json!(r.prompt))}]);
    if serde_json::to_vec(&payload).map_err(|_| E::Protocol)?.len()
        + serde_json::to_vec(&r.selection)
            .map_err(|_| E::Protocol)?
            .len()
        + r.attempt_id.len()
        + r.cwd.as_os_str().len()
        + 512
        > 256 * 1024
    {
        return Err(E::UnsupportedConfiguration);
    }
    Ok(payload)
}
fn short(s: &Value, limit: usize) -> Option<&str> {
    s.as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= limit && !s.chars().any(char::is_control))
}
fn options(v: &Value) -> Result<Vec<&Value>, E> {
    if v.is_null() {
        return Ok(vec![]);
    }
    let opts = v.as_array().filter(|a| a.len() <= 128).ok_or(E::Protocol)?;
    Ok(opts.iter().collect())
}
fn values(opt: &Value) -> Result<Vec<String>, E> {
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
            let val = short(&it["value"], 256).ok_or(E::Protocol)?.to_owned();
            if out.contains(&val) {
                return Err(E::Protocol);
            }
            out.push(val);
        }
    }
    Ok(out)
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
            models = values(opt)?
                .into_iter()
                .map(|v| AgentModel {
                    model_id: v.clone(),
                    name: v,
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
) -> Result<(), E> {
    let mut desired = Vec::new();
    if let Some(m) = &c.model {
        if !d.models.iter().any(|a| &a.model_id == m) {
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

pub(super) struct Ready {
    pub descriptor: AgentDescriptor,
    pub completion: Option<RunCompletion>,
}
pub(super) struct Input<'a> {
    pub config: &'a AgentConfiguration,
    pub role: Option<super::roles::Route>,
    pub prompt: Value,
    pub tx: &'a mpsc::Sender<RunEvent>,
}
pub(super) async fn exchange(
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

#[allow(
    dead_code,
    reason = "Worker signals are consumed outside the read-only adapter"
)]
pub(crate) enum WorkerSignal {
    Launched(u32, tokio::sync::oneshot::Sender<()>),
    Dispatch(tokio::sync::oneshot::Sender<()>),
    Text(String),
    ReapFailed,
}

// Vibe 3.2.1: vibe/core/agents/models.py ApprovalPolicyName and
// vibe/acp/agent.py set_config_option. An executable name is not mode evidence.
async fn full_access(rpc: &mut Rpc, session: &str) -> Result<(), E> {
    let result = rpc
        .call(
            "session/set_config_option",
            json!({"sessionId":session,"configId":"mode","value":"auto-approve"}),
        )
        .await
        .map_err(|_| E::PolicyUnsupported)?;
    let opts = options(&result["configOptions"])?;
    let mut modes = opts.into_iter().filter(|opt| opt["id"] == "mode");
    let mode = modes.next().ok_or(E::PolicyUnsupported)?;
    if modes.next().is_some()
        || mode["type"] != "select"
        || mode["category"] != "mode"
        || mode["currentValue"] != "auto-approve"
        || !values(mode)?.iter().any(|v| v == "auto-approve")
    {
        return Err(E::PolicyUnsupported);
    }
    rpc.options = Some(result["configOptions"].clone());
    Ok(())
}

#[allow(
    clippy::too_many_arguments,
    reason = "Preserve the existing read-only adapter signature"
)]
pub(super) async fn exchange_inner(
    root: &Path,
    cwd: &Path,
    rec: &Record,
    path: &Path,
    input: Option<&Input<'_>>,
    stop: watch::Receiver<bool>,
    shutdown: watch::Receiver<bool>,
    worker: Option<(&mpsc::Sender<WorkerSignal>, &str)>,
    tools: Option<&std::sync::Arc<toolkits::Grant>>,
    staged: Option<&super::installation::Active>,
) -> Result<Ready, RunFailure> {
    let pre = |e| fail(e, false);
    if *stop.borrow() || *shutdown.borrow() {
        return Err(pre(E::Cancelled));
    }
    let (mut command, profile) = launch::command(root, cwd, rec, path).map_err(pre)?;
    let role = input.and_then(|input| input.role);
    let reviewing = matches!(role, Some(super::roles::Route::Verify));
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
        .then(|| super::pi_configured::inventory().into_iter().next())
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
        providers::vibe_plan::prepare(&mut command, root, rec, path).map_err(pre)?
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
        Some(super::roles::runtime(rec, &[path]).map_err(pre)?)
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
        .env_remove("SAKTI_PI_REVIEW_SCHEMA");
    let mut lifecycle = None;
    if (pi_guard.is_some() || worker.is_some())
        && let Some(grant) = tools
    {
        lifecycle = toolkits::mcp::Bridge::prepare(&mut command, grant).ok();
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
        super::disk::directory(&home).map_err(|_| pre(E::Unavailable))?;
        providers::vibe::worker_profile(&home).map_err(pre)?;
        command
            .env("VIBE_HOME", &home)
            .env_remove("VIBE_DISABLED_TOOLS")
            .env_remove("VIBE_ENABLED_TOOLS");
        mcp_server = codedb_vibe::prepare(&mut command, &home, root, cwd, &rec.version);
        if mcp_server.is_none()
            && let Some((_, operation)) = worker
        {
            command_grant = super::vibe_codedb_command::prepare(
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
        let (session, d, negotiated) = timeout(Duration::from_secs(15), async {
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
                    .and_then(|identity| providers::vibe_plan::identity(&identity, &vibe_domain));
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
            if pi_guard
                .as_ref()
                .is_some_and(|g| !g.used(lifecycle.is_some()))
            {
                return Err(E::PolicyUnsupported);
            }
            if worker.is_some() {
                full_access(&mut rpc, &id).await?;
            }
            let d = descriptor(rec, &new, &new["configOptions"])?;
            if let Some(i) = input {
                apply(&mut rpc, &new, &id, i.config, &d).await?;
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
            Ok::<_, E>((id, d, negotiated))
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
            let hint = r#"Optional Sakti tools: pipe one JSON object to "$SAKTI_LIFECYCLE" with no arguments. Send {} to list or {"name":"complete_task","arguments":{"report":"..."}} to call. Reports are unverified. Never print your environment."#;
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
            rpc.tools = Some(toolkits::Session::start(grant, &session, &mut params));
        } else if let Some(bridge) = &lifecycle
            && (worker.is_some() || bridge.ready())
            && let Some(grant) = tools
        {
            let hints = grant.guidance();
            if hints.len() > 32768 {
                return Err(E::Protocol);
            }
            params["prompt"]
                .as_array_mut()
                .ok_or(E::Protocol)?
                .push(json!({"type":"text","text":hints}));
        } else if tools.is_some() {
            tracing::debug!(
                event = "lifecycle_tools_unavailable",
                provider = rec.key(),
                fallback = "same_turn"
            );
        }
        if serde_json::to_vec(&params).map_err(|_| E::Protocol)?.len() > 256 * 1024 {
            return Err(E::ReplyTooLarge);
        }
        if role.is_some() {
            super::roles::private_empty(cwd)?;
        }
        // Set BEFORE the first prompt byte can reach the process.
        sent.store(true, Ordering::Release);
        if let Some(bridge) = &lifecycle {
            bridge.arm();
        }
        let id = rpc.start("session/prompt", params).await?;
        // A Pi provider may be quiet while preparing a tool call or
        // continuing after its result. The overall exchange still has a
        // fixed deadline and remains cancellable during that wait.
        let frame_timeout = if rec.key() == "pi" && tools.is_some() {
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
                        input
                            .tx
                            .send(RunEvent::TextDelta(t))
                            .await
                            .map_err(|_| E::Protocol)?;
                    }
                }
                Frame::Result(v) => {
                    if !nonblank || v["stopReason"] != "end_turn" {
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
                    if matches!(role, Some(super::roles::Route::Verify)) && rec.key() == "pi" {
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

// Worker-only Vibe request builder. This capability is not proof that a
// session is quiescent: do not feed load through the ordinary ACP call loop,
// which intentionally does not expose all replay and pending-request events.
#[allow(
    dead_code,
    reason = "Native transport requires pinned Vibe conformance"
)]
pub(crate) fn worker_load(init: &Value, cwd: &Path, id: &str) -> Option<Value> {
    (!id.is_empty()
        && id.len() <= 256
        && !id.chars().any(char::is_control)
        && init["protocolVersion"] == 1
        && init["agentInfo"]["name"] == "@mistralai/mistral-vibe"
        && init["agentInfo"]["version"] == "3.2.1"
        && init["agentCapabilities"]["loadSession"] == true)
        .then(|| {
            json!({"method":"session/load","params":{
                "sessionId":id,"cwd":cwd,"mcpServers":[]
            }})
        })
}
