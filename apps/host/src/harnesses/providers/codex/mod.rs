pub(crate) mod client;
mod plan;

use super::super::{
    disk,
    installation::Active,
    launch,
    process::Tree,
    registry::Record,
    roles,
    toolkits::{Grant, mcp::Bridge},
    turn::{self, Input, Ready, fail, stopped},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sakti_protocol::{AgentAvailability, AgentDescriptor, AgentModel, AgentOption};
use sakti_runtime_contract::{
    RunCompletion, RunErrorCode as E, RunFailure, prompts::tools::NO_SAKTI_TOOLS,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::{self, Read},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, BufReader},
    process::Command,
    sync::watch,
    time::timeout,
};
use uuid::Uuid;

const CODEX_OPTION: &str = "reasoning_effort";
const CATALOG_LIMIT: usize = 4 * 1024 * 1024;

// Registry bridge only for ACP; Plan and Verify use stock `codex app-server` below.
pub(super) fn prepare(c: &mut Command) {
    c.env("NO_COLOR", "1");
}

pub(crate) fn login_homes(root: &Path) -> PathBuf {
    root.join("harnesses/codex/login-homes")
}

// Called with the Host data lock, after owned process scopes are reaped.
pub(in super::super) fn clean_login_homes(root: &Path) -> io::Result<()> {
    // Unlike ephemeral role homes, every scoped Worker home is named
    // by operation. Never sweep one on PID/PGID absence or unknown proof.
    for leaf in ["scoped-homes", "worker-homes"] {
        let base = root.join("harnesses/codex").join(leaf);
        match base.canonicalize() {
            Ok(path) if path == base => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            _ => return Err(io::Error::other("invalid Codex worker home")),
        }
        for entry in fs::read_dir(&base)? {
            let entry = entry?;
            let name = entry.file_name();
            if let Some(op) = name.to_str()
                && Uuid::parse_str(op).is_ok_and(|id| id.to_string() == op)
                && entry.file_type()?.is_dir()
                && matches!(
                    super::super::worker_scope_proven_empty(root, op),
                    Ok(Some(true))
                )
            {
                fs::remove_dir_all(entry.path())?;
            }
        }
    }
    let parent = login_homes(root);
    let canonical = match parent.canonicalize() {
        Ok(path) => path,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if canonical != parent {
        return Err(io::Error::other("invalid Codex login home"));
    }
    for item in fs::read_dir(parent)? {
        let item = item?;
        let name = item.file_name();
        if name
            .to_str()
            .is_some_and(|name| Uuid::parse_str(name).is_ok_and(|id| id.to_string() == name))
            && item.file_type()?.is_dir()
        {
            fs::remove_dir_all(item.path())?;
        }
    }
    Ok(())
}

/// Active::checked verifies the pinned native package and all helpers.
pub(crate) fn locate_managed(
    dir: &Path,
    entry: &Path,
    receipt: &Value,
    version: &str,
) -> Option<PathBuf> {
    let path = dir.join("runtime/bin/codex");
    (receipt["version"] == version
        && receipt["relative"] == "runtime/bin/codex"
        && receipt["npm_tree"].is_null()
        && entry == path
        && path.canonicalize().ok()? == path
        && disk::read::<Value>(&dir.join("receipt.json"), 16384).ok()? == *receipt)
        .then_some(path)
}

fn owned_executable(path: &Path) -> bool {
    // SAFETY: geteuid reads the current process effective user ID.
    let uid = unsafe { libc::geteuid() };
    fs::metadata(path).is_ok_and(|m| {
        m.is_file()
            && m.mode() & 0o111 != 0
            && m.mode() & 0o6022 == 0
            && (m.uid() == 0 || m.uid() == uid)
    })
}

/// Resolves trusted native `codex` binaries (PATH first, verified managed fallback).
pub(in super::super) fn candidates(root: &Path, rec: &Record) -> Vec<PathBuf> {
    if !cfg!(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )) || rec.key() != "codex"
    {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for candidate in launch::trusted("codex") {
        if let Ok(path) = candidate.canonicalize()
            && !path.starts_with(root)
            && owned_executable(&path)
            && seen.insert(path.clone())
        {
            out.push(path);
        }
    }
    let base = root.join("harnesses/codex");
    if let Ok(active) = disk::read::<Active>(&base.join("active.json"), 16384)
        && let Ok(receipt) = serde_json::to_value(&active)
        && let Some(entry) = active.checked(&base, rec)
        && let Some(op) = receipt["op"].as_str()
        && let dir = base.join("versions").join(op)
        && let Some(exe) = locate_managed(&dir, &entry, &receipt, &rec.version)
        && let Ok(exe) = exe.canonicalize()
        && exe.starts_with(&dir)
        && owned_executable(&exe)
        && seen.insert(exe.clone())
    {
        out.push(exe);
    }
    out
}

pub(crate) struct Login {
    workspace: String,
    user: String,
    auth: Value,
}

impl Login {
    pub(crate) fn configured() -> Result<Self, E> {
        let directory = match std::env::var_os("CODEX_HOME") {
            Some(path) => PathBuf::from(path),
            None => PathBuf::from(std::env::var_os("HOME").ok_or(E::AuthRequired)?).join(".codex"),
        };
        if !directory.is_absolute() {
            return Err(E::AuthRequired);
        }
        Self::read(&directory.join("auth.json"))
    }

    pub(crate) fn read(path: &Path) -> Result<Self, E> {
        const LIMIT: u64 = 64 * 1024;
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .map_err(|_| E::AuthRequired)?;
        let metadata = file.metadata().map_err(|_| E::AuthRequired)?;
        // SAFETY: geteuid reads the current process identity.
        if !metadata.is_file()
            || metadata.mode() & 0o077 != 0
            || metadata.nlink() != 1
            || metadata.uid() != unsafe { libc::geteuid() }
        {
            return Err(E::AuthRequired);
        }
        let mut bytes = Vec::new();
        file.take(LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| E::AuthRequired)?;
        if bytes.len() as u64 > LIMIT {
            return Err(E::AuthRequired);
        }
        use crate::worker_execution::native_resume::evidence::Unique;
        let Unique(auth) = serde_json::from_slice(&bytes).map_err(|_| E::AuthRequired)?;
        if auth["auth_mode"] != "chatgpt" || !auth["OPENAI_API_KEY"].is_null() {
            return Err(E::AuthRequired);
        }
        let tokens = &auth["tokens"];
        let claim = |field: &str| -> Result<Value, E> {
            let jwt = tokens[field].as_str().ok_or(E::AuthRequired)?;
            let payload = jwt.split('.').nth(1).ok_or(E::AuthRequired)?;
            let bytes = URL_SAFE_NO_PAD
                .decode(payload)
                .map_err(|_| E::AuthRequired)?;
            let Unique(payload) = serde_json::from_slice(&bytes).map_err(|_| E::AuthRequired)?;
            Ok(payload)
        };
        let id = claim("id_token")?;
        let access = claim("access_token")?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| E::AuthRequired)?
            .as_secs();
        if access["exp"].as_u64().is_none_or(|exp| exp <= now) {
            return Err(E::AuthRequired);
        }
        let identity = "https://api.openai.com/auth";
        let field = |field: &Value| {
            field
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
                .map(str::to_owned)
                .ok_or(E::AuthRequired)
        };
        let workspace = field(&tokens["account_id"])?;
        let user = field(&access[identity]["chatgpt_user_id"])?;
        if access[identity]["chatgpt_account_id"] != workspace
            || id[identity]["chatgpt_account_id"] != workspace
            || id[identity]["chatgpt_user_id"] != user
        {
            return Err(E::AuthRequired);
        }
        Ok(Self {
            workspace,
            user,
            auth: json!({"auth_mode":"chatgpt","last_refresh":auth["last_refresh"],
                "tokens":{"account_id":tokens["account_id"],"id_token":tokens["id_token"],
                    "access_token":tokens["access_token"],"refresh_token":""}}),
        })
    }

    pub(crate) fn install(&self, path: &Path) -> Result<(), E> {
        disk::json(path, &self.auth).map_err(|_| E::Unavailable)
    }

    pub(crate) fn owner(&self) -> client::Owner {
        client::Owner::Login {
            user: self.user.clone(),
            workspace: self.workspace.clone(),
        }
    }

    pub(crate) fn bind(&self, policy: [u8; 32]) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(b"sakti.worker.codex.chatgpt.v1");
        hash.update(policy);
        hash.update(self.workspace.as_bytes());
        hash.update([0]);
        hash.update(self.user.as_bytes());
        hash.finalize().into()
    }
}

struct EphemeralHome(PathBuf);

pub(crate) fn codex_worker_checkpoint(
    host: &super::super::Harnesses,
    run: &crate::worker_execution::WorkerRun,
) -> Option<crate::worker_execution::native_resume::Verified> {
    use crate::worker_execution::native_resume::{Verified, evidence};
    if run.selection.profile_id.is_some() || !roles::worker_available(host, "codex") {
        return None;
    }
    let record = super::super::registry::get("codex")?;
    let executable = roles::candidates(&host.root(), record, Some(roles::Route::Worker))
        .ok()?
        .into_iter()
        .next()?;
    let runtime = roles::runtime(record, &[&executable]).ok()?;
    let configuration = &run.selection.configuration;
    let model = configuration.model.as_deref()?;
    let effort = configuration.options.get(CODEX_OPTION)?;
    let login = Login::configured().ok()?;
    Some(Verified {
        install: login.bind(Sha256::digest(runtime.as_bytes()).into()),
        policy: login.bind(evidence::codemode_policy(
            run,
            "codex",
            CODEX_OPTION,
            model,
            effort,
        )?),
        requires_principal: false,
        first_session_pending: true,
        session: evidence::codex_codemode_session,
        missing: evidence::codex_codemode_missing,
    })
}
impl EphemeralHome {
    fn create(root: &Path) -> Result<Self, E> {
        let parent = login_homes(root);
        disk::directory(&parent).map_err(|_| E::Unavailable)?;
        let dir = parent.join(Uuid::new_v4().to_string());
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(|_| E::Unavailable)?;
        Ok(Self(dir))
    }
}
impl Drop for EphemeralHome {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn short_token(value: &Value, limit: usize) -> Option<&str> {
    value
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= limit && !s.chars().any(char::is_control))
}

pub(crate) fn codemode_startup_config(
    catalog_path: &Path,
    bridge: &Bridge,
    native_tools: &super::native_tools::EffectiveNativeTools,
) -> Value {
    codemode_config(catalog_path, bridge.descriptor(), native_tools)
}
pub(crate) fn codemode_config(
    catalog_path: &Path,
    servers: Value,
    native_tools: &super::native_tools::EffectiveNativeTools,
) -> Value {
    json!({"model_catalog_json":catalog_path, "approval_policy":"never", "sandbox_mode":"read-only",
        "web_search":native_tools.codex_web_search.as_str(), "mcp_servers":servers,
        "agents":{"enabled":false},
        "features":{"shell_tool":false, "view_image":false, "multi_agent":false, "multi_agent_v2":false,
            "hooks":false,"plugins":false,"apps":false,"goals":false,"code_mode":false},
        "tools":{"update_plan":{"enabled":false},"experimental_request_user_input":{"enabled":false}}})
}

pub(crate) fn strip_model_catalog(mut catalog: Value) -> Result<Value, E> {
    let models = catalog
        .get_mut("models")
        .and_then(Value::as_array_mut)
        .filter(|list| !list.is_empty())
        .ok_or(E::PolicyUnsupported)?;
    for model in models.iter_mut() {
        let obj = model.as_object_mut().ok_or(E::PolicyUnsupported)?;
        obj.insert("shell_type".into(), json!("disabled"));
        obj.insert("tool_mode".into(), json!("direct"));
        obj.insert("apply_patch_tool_type".into(), Value::Null);
        obj.insert("experimental_supported_tools".into(), json!([]));
        obj.insert("supports_search_tool".into(), json!(false));
        obj.insert("multi_agent_version".into(), json!("disabled"));
    }
    Ok(catalog)
}

pub(crate) async fn prepare_codemode_startup(
    exe: &Path,
    private_home: &Path,
    bridge: &Bridge,
    tools: &super::native_tools::EffectiveNativeTools,
) -> Result<Value, E> {
    let catalog = prepare_stripped_catalog(exe, private_home).await?;
    Ok(codemode_startup_config(&catalog, bridge, tools))
}

async fn prepare_stripped_catalog(exe: &Path, home: &Path) -> Result<PathBuf, E> {
    let mut cmd = Command::new(exe);
    cmd.args(["debug", "models", "--bundled"])
        .current_dir(home)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("CODEX_HOME", home)
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|_| E::Unavailable)?;
    let stdout = child.stdout.take().ok_or(E::Protocol)?;
    let bytes = timeout(Duration::from_secs(10), async {
        let mut out = Vec::new();
        stdout
            .take((CATALOG_LIMIT + 1) as u64)
            .read_to_end(&mut out)
            .await
            .map_err(|_| E::Protocol)?;
        let status = child.wait().await.map_err(|_| E::Protocol)?;
        if !status.success() || out.len() > CATALOG_LIMIT {
            return Err(E::PolicyUnsupported);
        }
        Ok(out)
    })
    .await
    .map_err(|_| E::Timeout)??;
    let stripped =
        strip_model_catalog(serde_json::from_slice(&bytes).map_err(|_| E::PolicyUnsupported)?)?;
    let path = home.join("models.json");
    disk::json(&path, &stripped).map_err(|_| E::Unavailable)?;
    Ok(path)
}

fn descriptor_from_models(rec: &Record, models: &[Value]) -> Result<AgentDescriptor, E> {
    let mut out_models = Vec::new();
    let mut efforts = Vec::new();
    for row in models {
        if row["hidden"] == true {
            continue;
        }
        let id = short_token(&row["id"], 256).ok_or(E::Protocol)?;
        if out_models.iter().any(|m: &AgentModel| m.model_id == id) {
            continue;
        }
        let name = short_token(&row["displayName"], 256).unwrap_or(id);
        out_models.push(AgentModel {
            model_id: id.to_owned(),
            name: name.to_owned(),
        });
        if let Some(supported) = row["supportedReasoningEfforts"].as_array() {
            for item in supported {
                if let Some(level) = short_token(&item["reasoningEffort"], 64)
                    && !efforts.iter().any(|existing| existing == level)
                {
                    efforts.push(level.to_owned());
                }
            }
        }
    }
    let options = if efforts.is_empty() {
        Vec::new()
    } else {
        vec![AgentOption {
            option_id: CODEX_OPTION.into(),
            name: "Reasoning effort".into(),
            values: efforts,
        }]
    };
    Ok(AgentDescriptor {
        agent_id: rec.key().into(),
        name: rec.name.clone(),
        availability: AgentAvailability::Available,
        models: out_models,
        options,
    })
}

#[derive(Clone, Copy)]
enum Tools<'a> {
    Disabled,
    Native(Option<&'a Arc<Grant>>),
    Codemode(&'a Arc<Grant>),
}

/// Runs a probe or a role turn on stock `codex app-server`.
pub(in super::super) async fn exchange(
    root: &Path,
    cwd: &Path,
    rec: &Record,
    exe: &Path,
    input: Option<&Input<'_>>,
    stop: (watch::Receiver<bool>, watch::Receiver<bool>),
    grant: Option<&Arc<Grant>>,
) -> Result<Ready, RunFailure> {
    let (stop, shutdown) = stop;
    let pre = |e| fail(e, false);
    if *stop.borrow() || *shutdown.borrow() {
        return Err(pre(E::Cancelled));
    }
    let login = Login::configured().map_err(pre)?;
    let tools = if input.is_some() {
        Tools::Native(grant)
    } else {
        Tools::Disabled
    };
    exchange_with_login(root, cwd, rec, exe, &login, input, stop, shutdown, tools).await
}

fn codex_text(text: &str) -> Value {
    json!({"type":"text","text":text,"text_elements":[]})
}

// Only consume the three bounded entries produced by turn::text_input. Never strip or
// interpret markup from the user's literal text. The real provider base prompt is untouched.
fn render_native<'a>(
    prompt: &'a Value,
    plan: &crate::plan::native::NativePlan,
    resumed: bool,
) -> Result<(String, Vec<Value>, &'static str), E> {
    let [standing, history, message] = prompt.as_array().ok_or(E::Protocol)?.as_slice() else {
        return Err(E::Protocol);
    };
    let text = |v: &'a Value| {
        v["text"]
            .as_str()
            .filter(|_| v["type"] == "text")
            .ok_or(E::Protocol)
    };
    let standing = plan.native_instructions(text(standing)?, resumed);
    let history = text(history)?;
    let seed = history
        .strip_prefix("Completed Host exchanges (JSON): ")
        .ok_or(E::Protocol)?;
    let user: String = serde_json::from_str(
        text(message)?
            .strip_prefix("Current user message (JSON string): ")
            .ok_or(E::Protocol)?,
    )
    .map_err(|_| E::Protocol)?;
    let mut items = Vec::with_capacity(3);
    let replacement = !resumed && seed != "[]";
    if replacement {
        items.push(codex_text(history));
    }
    if let Some(context) = plan.with_turn_update(resumed) {
        if context.len() > 64 * 1024 {
            return Err(E::ReplyTooLarge);
        }
        if !context.is_empty() {
            items.push(codex_text(&format!(
                "Changed Host turn context (data): {context}"
            )));
        }
    }
    items.push(codex_text(&user));
    let bytes = serde_json::to_vec(&items)
        .map_err(|_| E::Protocol)?
        .len()
        .saturating_add(
            serde_json::to_vec(&standing)
                .map_err(|_| E::Protocol)?
                .len(),
        );
    if bytes > 256 * 1024 {
        return Err(E::ReplyTooLarge);
    }
    Ok((
        standing,
        items,
        if resumed {
            "continued"
        } else if replacement {
            "replacement"
        } else {
            "started"
        },
    ))
}

/// Runs an explicit Code Mode role turn on stock `codex app-server`.
/// Combines the stripped model catalog, strict tool/workflow flags,
/// role-gated `web_search`, and single-tool `sakti.sakti_codemode` MCP proof.
pub(in super::super) async fn exchange_codemode(
    root: &Path,
    cwd: &Path,
    rec: &Record,
    exe: &Path,
    input: &Input<'_>,
    stop: (watch::Receiver<bool>, watch::Receiver<bool>),
    grant: &Arc<Grant>,
) -> Result<Ready, RunFailure> {
    let (stop, shutdown) = stop;
    let pre = |e| fail(e, false);
    if *stop.borrow() || *shutdown.borrow() {
        return Err(pre(E::Cancelled));
    }
    if rec.key() != "codex"
        || rec.version != "2.14.0"
        || !grant.is_codemode()
        || !grant.allows_tool("sakti_codemode")
    {
        return Err(pre(E::PolicyUnsupported));
    }
    let login = Login::configured().map_err(pre)?;
    grant
        .with_clock(exchange_with_login(
            root,
            cwd,
            rec,
            exe,
            &login,
            Some(input),
            stop,
            shutdown,
            Tools::Codemode(grant),
        ))
        .await
}

#[allow(
    clippy::too_many_arguments,
    reason = "Internal test seam accepts an explicit Login without mutating process env"
)]
async fn exchange_with_login(
    root: &Path,
    cwd: &Path,
    rec: &Record,
    exe: &Path,
    login: &Login,
    input: Option<&Input<'_>>,
    stop: watch::Receiver<bool>,
    shutdown: watch::Receiver<bool>,
    tools: Tools<'_>,
) -> Result<Ready, RunFailure> {
    let mut discarded = None;
    let result = exchange_attempt(
        root,
        cwd,
        rec,
        exe,
        login,
        input,
        stop.clone(),
        shutdown.clone(),
        tools,
        false,
        &mut discarded,
    )
    .await;
    let Some(reason) = discarded else {
        return result;
    };
    tracing::info!(event = "codex_checkpoint_replaced", reason);
    exchange_attempt(
        root, cwd, rec, exe, login, input, stop, shutdown, tools, true, &mut None,
    )
    .await
}

#[allow(
    clippy::too_many_arguments,
    reason = "Share the same role grant and cancellation across checkpoint replacement"
)]
async fn exchange_attempt(
    root: &Path,
    cwd: &Path,
    rec: &Record,
    exe: &Path,
    login: &Login,
    input: Option<&Input<'_>>,
    stop: watch::Receiver<bool>,
    shutdown: watch::Receiver<bool>,
    tools: Tools<'_>,
    skip_checkpoint: bool,
    discarded: &mut Option<&'static str>,
) -> Result<Ready, RunFailure> {
    let pre = |e| fail(e, false);
    if *stop.borrow() || *shutdown.borrow() {
        return Err(pre(E::Cancelled));
    }
    let home = EphemeralHome::create(root).map_err(pre)?;
    let codex_home = home.0.join(".codex");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&codex_home)
        .map_err(|_| pre(E::Unavailable))?;
    login.install(&codex_home.join("auth.json")).map_err(pre)?;
    let worker = match tools {
        Tools::Codemode(grant) => grant
            .native_worker()
            .map(|(run, store)| (grant, run, store)),
        _ => None,
    };
    if let Some((_, run, store)) = worker {
        if !crate::worker_execution::native_resume::matches_store(run, store)
            || cwd != store.join("cwd")
        {
            return Err(pre(E::PolicyUnsupported));
        }
        let sessions = store.join("sessions");
        disk::directory(&sessions).map_err(|_| pre(E::PolicyUnsupported))?;
        std::os::unix::fs::symlink(&sessions, codex_home.join("sessions"))
            .map_err(|_| pre(E::PolicyUnsupported))?;
    }
    let native = matches!(tools, Tools::Native(_));
    let codemode = matches!(tools, Tools::Codemode(_));
    if codemode {
        roles::private_empty(cwd).map_err(pre)?;
    }
    let native_tools = match tools {
        Tools::Codemode(grant) => {
            let role = grant
                .codemode_role()
                .ok_or_else(|| pre(E::PolicyUnsupported))?;
            Some(
                super::native_tools::NativeToolsConfig::bundled()
                    .map_err(|_| pre(E::PolicyUnsupported))?
                    .effective_for_role(role),
            )
        }
        _ => None,
    };
    let bridge = match tools {
        Tools::Native(Some(grant)) | Tools::Codemode(grant) => {
            Some(Bridge::stdio(grant).map_err(|_| pre(E::Unavailable))?)
        }
        _ => None,
    };
    let (native_plan, role) = match tools {
        Tools::Native(Some(g)) => (g.native_plan(), None),
        Tools::Codemode(g) => (g.native_plan(), g.continuity_role()),
        _ => (None, None),
    };
    let plan = native_plan
        .map(|(selection, p)| plan::Binding::new(p, selection, rec, exe, login, role))
        .transpose()
        .map_err(pre)?;
    use plan::Restore;
    let continuity = native_plan
        .filter(|(_, p)| p.delivery.is_some())
        .map(|(_, p)| p);
    let restore = match plan
        .as_ref()
        .filter(|_| !skip_checkpoint)
        .map(|binding| binding.restore(&codex_home, cwd))
        .transpose()
        .map_err(pre)?
    {
        Some(Restore::Resumed(saved)) => Some(saved),
        Some(Restore::Incompatible(reason)) => {
            // Checkpoint-specific and pre-offer: no process started and no prompt was
            // sent, so this is a fresh session with reseeded Host context, not a resend.
            tracing::debug!(event = "codex_checkpoint_replaced", reason);
            None
        }
        Some(Restore::Fresh) | None => None,
    };
    let catalog_path = if input.is_some() && !native && !codemode {
        Some(
            prepare_stripped_catalog(exe, &codex_home)
                .await
                .map_err(pre)?,
        )
    } else {
        None
    };

    let mut command = Command::new(exe);
    command
        .current_dir(cwd)
        .args([
            "app-server",
            "--strict-config",
            "--listen",
            "stdio://",
            "-c",
            "cli_auth_credentials_store=\"file\"",
        ])
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("CODEX_HOME", &codex_home)
        .env("HOME", &home.0)
        .env("NO_COLOR", "1");
    if worker.is_some() {
        // SAFETY: umask is async-signal-safe and applies only to the child.
        unsafe {
            command.pre_exec(|| {
                libc::umask(0o077);
                Ok(())
            });
        }
    }
    for key in ["LANG", "SSL_CERT_FILE", "SSL_CERT_DIR"] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }

    // Install restrictions before server startup, not just on thread/start.
    // Do not substitute a post-launch item tripwire for unavailable controls.
    let mut cfg = if codemode {
        let bridge = bridge.as_ref().ok_or_else(|| pre(E::PolicyUnsupported))?;
        let native_tools = native_tools
            .as_ref()
            .ok_or_else(|| pre(E::PolicyUnsupported))?;
        prepare_codemode_startup(exe, &codex_home, bridge, native_tools)
            .await
            .map_err(pre)?
    } else if native {
        // Keep verified execution controls and the Host-supplied MCP server.
        // Built-in model tools can use the read-only sandbox.
        json!({
            "approval_policy":"never", "sandbox_mode":"read-only", "web_search":"disabled",
            "features":{"hooks":false,"plugins":false,"apps":false,"goals":false,
                "multi_agent":false,"multi_agent_v2":false,"code_mode":false},
            "agents":{"enabled":false},
            "mcp_servers":bridge.as_ref().map_or_else(|| json!({}), Bridge::descriptor)
        })
    } else {
        let mut cfg = json!({
            "approval_policy":"never", "sandbox_mode":"read-only", "web_search":"disabled",
            "features": {
                "shell_tool":false, "view_image":false, "multi_agent":false,
                "multi_agent_v2":false, "hooks":false, "plugins":false,
                "apps":false, "goals":false, "code_mode":false
            },
            "agents":{"enabled":false}, "mcp_servers":{},
            "tools":{"update_plan":{"enabled":false},"experimental_request_user_input":{"enabled":false}}
        });
        if let Some(path) = catalog_path {
            cfg["model_catalog_json"] = json!(path);
        }
        cfg
    };
    fn configure(cmd: &mut Command, key: &str, value: &Value) {
        if let Some(map) = value.as_object().filter(|map| !map.is_empty()) {
            for (name, v) in map {
                let child = if key.is_empty() {
                    name.clone()
                } else {
                    format!("{key}.{name}")
                };
                configure(cmd, &child, v);
            }
        } else {
            let literal = if value.as_object().is_some_and(serde_json::Map::is_empty) {
                "{}".into()
            } else {
                value.to_string()
            };
            cmd.arg("-c").arg(format!("{key}={literal}"));
        }
    }
    configure(&mut command, "", &cfg);
    let scope_root = root.to_owned();
    let needs_scope = native || codemode;
    let operation = match tools {
        Tools::Codemode(g) => g.worker_operation().map(str::to_owned),
        _ => None,
    };
    let mut tree = tokio::task::spawn_blocking(move || {
        if needs_scope {
            Tree::required_scope(command, &scope_root, operation.as_deref())
        } else {
            Tree::managed(command, &scope_root, None)
        }
    })
    .await
    .map_err(|_| pre(E::Cancelled))?
    .map_err(pre)?;
    if let Some(bridge) = &bridge {
        let pid = tree.child.id().ok_or_else(|| pre(E::Cancelled))?;
        let group = tree
            .scope_cgroup()
            .ok_or_else(|| pre(E::PolicyUnsupported))?;
        bridge
            .bind_scope(pid, group)
            .map_err(|_| pre(E::PolicyUnsupported))?;
    }
    let diagnostics = tree.child.stderr.take().map(|mut stderr| {
        tokio::spawn(async move {
            let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
        })
    });
    let mut stdin = tree.child.stdin.take().expect("piped stdin");
    let mut stdout = BufReader::new(tree.child.stdout.take().expect("piped stdout"));
    let sent = AtomicBool::new(false);
    let mut cancel = None;
    let mut checkpoint = None;
    let mut rejected_checkpoint = None;
    let allow_web_search = native_tools.as_ref().is_some_and(|n| {
        !matches!(
            n.codex_web_search,
            super::native_tools::CodexWebSearch::Disabled
        )
    });
    let task = async {
        tree.verify()?;
        if let Tools::Codemode(g) = tools {
            g.worker_gate(Some(tree.child.id().ok_or(E::Protocol)?))
                .await?;
        }
        let mut io = client::Wire {
            input: &mut stdin,
            output: &mut stdout,
        };
        let mut client = if codemode {
            client::Client::new_codemode(login.owner(), allow_web_search)
        } else {
            client::Client::new(login.owner(), !native)
        };
        client.continuity = continuity.is_some();
        client.initialize(&mut io, &codex_home).await?;
        tracing::debug!(event = "codex_role_initialized", codemode);
        let descriptor = descriptor_from_models(rec, client.models())?;
        let Some(input) = input else {
            return Ok(Ready {
                descriptor,
                completion: None,
            });
        };
        let custom_model = crate::agents::model_preferences::is_custom_at(
            root,
            "codex",
            input.config.model.as_deref(),
        )
        .await;
        if input.config.options.keys().any(|k| k != CODEX_OPTION)
            || input.config.model.as_ref().is_some_and(|m| {
                !custom_model && !descriptor.models.iter().any(|row| &row.model_id == m)
            })
        {
            return Err(E::UnsupportedConfiguration);
        }
        client.verify_config(&mut io, cwd, &cfg).await?;
        tracing::debug!(event = "codex_role_config_verified", codemode);
        use crate::worker_execution::native_resume::{Request, Response, evidence};
        let worker_restore = if let Some((grant, _, store)) = worker {
            let Response::Open {
                store: admitted,
                restore,
            } = grant.worker_native_request(Request::Open).await?
            else {
                return Err(E::PolicyUnsupported);
            };
            if admitted != *store {
                return Err(E::PolicyUnsupported);
            }
            restore
        } else {
            None
        };
        if let Some(level) = input.config.options.get(CODEX_OPTION) {
            cfg["model_reasoning_effort"] = json!(level);
        }
        let mut opening = json!({
                    "cwd":cwd, "model":input.config.model, "modelProvider":"openai",
                    "ephemeral":plan.is_none() && worker.is_none(), "approvalPolicy":"never", "approvalsReviewer":"user",
                    "sandbox":"read-only", "config":cfg
        });
        let rendered = continuity
            .map(|p| render_native(&input.prompt, p, restore.is_some()))
            .transpose()?;
        if let Some((instructions, _, _)) = &rendered {
            opening["developerInstructions"] = json!(instructions);
        }
        if let Some(saved) = &restore {
            let params = opening.as_object_mut().ok_or(E::Protocol)?;
            params.remove("ephemeral");
            params.insert("threadId".into(), json!(saved.id));
            params.insert("excludeTurns".into(), json!(true));
        }
        if let Some(id) = &worker_restore {
            let params = opening.as_object_mut().ok_or(E::Protocol)?;
            params.remove("ephemeral");
            params.insert("threadId".into(), json!(id));
            params.insert("excludeTurns".into(), json!(true));
        }
        let opened = client
            .open(
                &mut io,
                opening,
                restore.is_some() || worker_restore.is_some(),
                custom_model,
            )
            .await?;
        tracing::debug!(
            event = "codex_role_thread_opened",
            resumed = restore.is_some(),
            codemode
        );
        if restore.is_some()
            && let Some(prior) = continuity.and_then(|p| p.previous.as_deref())
            && prior.effective_model.as_deref() != opened["model"].as_str()
        {
            // Post-resume, pre-offer. The resumed thread is not the authorized model, so it
            // cannot be offered. This is outside the pre-launch checkpoint boundary.
            rejected_checkpoint = Some("model");
            return Err(E::PolicyUnsupported);
        }
        let effective_effort = match continuity.and_then(|_| opened.get("reasoningEffort")) {
            None | Some(Value::Null) => None,
            Some(v) => Some(short_token(v, 64).ok_or(E::Protocol)?.to_owned()),
        };
        if let Some(saved) = &restore {
            if let Some(latest) = &saved.latest_completed {
                if saved.effective_effort != effective_effort {
                    rejected_checkpoint = Some("effort");
                    return Err(E::PolicyUnsupported);
                }
                let history = client.history_at(&mut io, saved.id, Some(latest)).await;
                if matches!(history, Err(E::PolicyUnsupported)) {
                    rejected_checkpoint = Some("history");
                }
                history?;
            } else {
                client.history(&mut io, saved.id).await?;
            }
        }
        let mut items = if let Some((grant, run, _)) = worker {
            let id = opened["thread"]["id"].as_str().ok_or(E::Protocol)?;
            if let Some(expected) = &worker_restore {
                if id != expected {
                    return Err(E::PolicyUnsupported);
                }
                client.history(&mut io, expected).await?;
            }
            let model = opened["model"].as_str().ok_or(E::Protocol)?;
            let effort = opened["reasoningEffort"]
                .as_str()
                .ok_or(E::UnsupportedConfiguration)?;
            let policy = evidence::codemode_policy(run, "codex", CODEX_OPTION, model, effort)
                .ok_or(E::UnsupportedConfiguration)?;
            let answer = grant
                .worker_native_request(Request::Ready {
                    id: id.to_owned(),
                    policy: login.bind(policy),
                    bridge_context: None,
                })
                .await?;
            let mut items = Vec::new();
            if worker_restore.is_none() {
                let instructions = input.prompt[0]["text"].as_str().ok_or(E::Protocol)?;
                items.push(codex_text(instructions));
            }
            items.push(codex_text(
                &crate::worker_execution::native_resume::worker_message(
                    run,
                    &input.prompt[2],
                    answer,
                )?,
            ));
            items
        } else if let Some((_, items, _)) = &rendered {
            items.clone()
        } else {
            input
                .prompt
                .as_array()
                .ok_or(E::Protocol)?
                .iter()
                .map(|item| item["text"].as_str().map(codex_text).ok_or(E::Protocol))
                .collect::<Result<Vec<_>, _>>()?
        };
        if codemode || input.role.is_some() {
            roles::private_empty(cwd)?;
        }
        tree.verify()?;
        if let Some(bridge) = &bridge {
            if codemode {
                client.codemode_ready(&mut io).await?;
            } else {
                client.mcp_ready(&mut io).await?;
            }
            if !bridge.ready() {
                return Err(E::PolicyUnsupported);
            }
            if let Tools::Codemode(g) = tools {
                g.confirm_index().await?;
                g.worker_gate(None).await?;
                g.bind_approval_session(opened["thread"]["id"].as_str().ok_or(E::Protocol)?);
            }
            // Restored reviewer/child sessions cannot call tools during late
            // configuration/capture. Arm their fresh bridge at the actual offer.
            if !matches!(tools, Tools::Codemode(g) if g.review_session().is_some()) {
                bridge.arm();
            }
        }
        if !codemode {
            let capability = match (bridge.as_ref(), &tools) {
                (Some(_), Tools::Native(Some(grant))) => grant.guidance(),
                _ => NO_SAKTI_TOOLS.to_owned(),
            };
            let first = items.first_mut().ok_or(E::Protocol)?;
            let text = first["text"].as_str().ok_or(E::Protocol)?;
            first["text"] = json!(format!("{capability}\n\n{text}"));
        }
        if serde_json::to_vec(&items).map_err(|_| E::Protocol)?.len() > 256 * 1024 {
            return Err(E::ReplyTooLarge);
        }
        tracing::debug!(
            event = "codex_role_dispatch",
            sakti_tools = bridge.is_some(),
            codemode
        );
        let items = Value::Array(items);
        let private_instructions = match tools {
            Tools::Codemode(grant) => grant.private_instructions(),
            _ => false,
        };
        if !private_instructions {
            if let Some((instructions, _, transition)) = &rendered {
                input
                    .record_continuity(
                        root,
                        &items,
                        opened["model"].as_str(),
                        Some(instructions),
                        crate::plan::native::InstructionDelivery::Native,
                        None,
                        transition,
                    )
                    .await;
            } else {
                input.record(root, &items, opened["model"].as_str()).await;
            }
        }
        if continuity.is_some()
            && let Tools::Codemode(g) = tools
            && !g.active().await
        {
            return Err(E::Cancelled);
        }
        if matches!(tools, Tools::Codemode(g) if g.review_session().is_some()) {
            bridge.as_ref().ok_or(E::PolicyUnsupported)?.arm();
        }
        sent.store(true, Ordering::Release);
        client.trace = input.trace(
            root,
            match tools {
                Tools::Codemode(g) => Some(g.as_ref()),
                Tools::Native(g) => g.map(Arc::as_ref),
                Tools::Disabled => None,
            },
        );
        let turn_params = json!({
            "threadId":opened["thread"]["id"], "cwd":cwd, "model":opened["model"],
            "effort":opened["reasoningEffort"], "approvalPolicy":"never",
            "approvalsReviewer":"user", "sandboxPolicy":{"type":"readOnly","networkAccess":false},
            "input":items
        });
        let outcome = match tools {
            Tools::Codemode(grant) => {
                let tx = if matches!(input.role, Some(roles::Route::Verify)) {
                    None
                } else {
                    Some(input.tx)
                };
                client
                    .turn_codemode(&mut io, turn_params, &mut cancel, tx, || {}, grant)
                    .await
            }
            _ => {
                client
                    .turn(&mut io, turn_params, &mut cancel, Some(input.tx), || {})
                    .await
            }
        };
        let usage = client.usage.take();
        if let (Some((operation, _)), Some(sample)) = (input.capture, usage.as_ref()) {
            crate::db::conversation_context::usage(root, operation, sample.clone()).await;
        }
        outcome?;
        if plan.is_some() {
            let (id, path) = client.rollout_path(&mut io).await?;
            let model = opened["model"].as_str().ok_or(E::Protocol)?.to_owned();
            let latest = client.completed_turn.take();
            if continuity.is_some() {
                client
                    .history_at(&mut io, &id, Some(latest.as_deref().ok_or(E::Protocol)?))
                    .await?;
            }
            let occupancy = usage.as_ref().and_then(|v| {
                // Codex TUI tokens_in_context_window uses LAST totalTokens. Never use session totals,
                // input/cached-token billing counters, window capacity alone, or stale turn frames.
                let window = v["context_limit"].as_u64().filter(|n| *n != 0)?;
                let used = v["last"]["totalTokens"]
                    .as_u64()
                    .filter(|n| *n > 0 && *n <= window)?;
                let bytes =
                    serde_json::to_vec(&("codex.last.v1", &id, &model, input.config, window))
                        .ok()?;
                Some(crate::plan::native::UsageSample {
                    basis: format!("{:x}", Sha256::digest(bytes)),
                    occupied_tokens: used,
                })
            });
            checkpoint = Some((
                id,
                path,
                model,
                (latest, effective_effort),
                crate::plan::native::TurnObservation {
                    compaction_id: client.compaction_id.take(),
                    usage: occupancy,
                },
            ));
        }
        Ok(Ready {
            descriptor,
            completion: Some(RunCompletion {
                provider_session_id: None,
            }),
        })
    };

    let result = tokio::select! {
        biased;
        _ = stopped(stop) => Err(E::Cancelled),
        _ = stopped(shutdown) => Err(E::Cancelled),
        r = turn::run_with_budget(input.and_then(|input| input.role), if codemode { 660 } else { 180 }, task) => r,
    };

    let was_sent = sent.load(Ordering::Acquire);
    if was_sent && let Tools::Native(Some(grant)) | Tools::Codemode(grant) = tools {
        grant.revoke();
    }
    if let Some(bridge) = &bridge {
        bridge.disarm();
    }
    if result.is_err()
        && let Some(frame) = cancel
    {
        let mut io = client::Wire {
            input: &mut stdin,
            output: &mut stdout,
        };
        let _ = timeout(Duration::from_millis(250), io.send(&frame)).await;
    }
    drop((stdin, stdout));
    let reaped = tree.reap().await;
    if let Some(task) = diagnostics {
        task.abort();
    }
    if let Err(e) = reaped {
        if let Tools::Codemode(g) = tools {
            g.worker_reap_failed().await;
        }
        return Err(fail(e, was_sent));
    }
    if result.is_ok()
        && let Some(bridge) = bridge
    {
        bridge.finish().await;
    }
    if let Tools::Native(Some(grant)) | Tools::Codemode(grant) = tools
        && grant.snapshot_rejected()
    {
        return Err(fail(E::Protocol, was_sent));
    }
    if let (Some(plan), Some((id, path, model, tail, observation))) = (plan, checkpoint)
        && result.is_ok()
    {
        plan.save(&codex_home, cwd, &id, Path::new(&path), &model, tail)
            .map_err(|e| fail(e, was_sent))?;
        if let Some(p) = continuity {
            let _ = p.observation.set(observation);
        }
    }
    drop(home);
    // A replacement requires a checkpoint-specific rejection, a reaped
    // process, and proof the prompt did not cross the provider boundary.
    // The replacement re-runs all startup and role policy checks.
    if !was_sent
        && matches!(result, Err(E::PolicyUnsupported))
        && matches!(role, Some("leader" | "onboarding"))
    {
        *discarded = rejected_checkpoint;
    }
    result.map_err(|e| fail(e, was_sent))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use client::turn::allowed_item_type;
    use sakti_protocol::AgentConfiguration;
    use sakti_runtime_contract::{DispatchState as D, RunEvent};
    use std::{collections::BTreeMap, os::unix::fs::PermissionsExt};
    use tokio::sync::mpsc;

    #[test]
    fn binds_both_user_and_workspace() {
        let mut login = Login {
            workspace: "workspace-a".into(),
            user: "user-a".into(),
            auth: Value::Null,
        };
        let account = json!({"account":{"type":"chatgpt"},"requiresOpenaiAuth":true,
            "userId":"user-a","workspaceRouting":{"chatgptAccountId":"workspace-a"}});
        let first = login.bind([1; 32]);
        assert!(login.owner().matches(&account));
        login.workspace = "workspace-b".into();
        assert!(!login.owner().matches(&account));
        assert_ne!(login.bind([1; 32]), first);
        login.workspace = "workspace-a".into();
        login.user = "user-b".into();
        assert!(!login.owner().matches(&account));
        assert_ne!(login.bind([1; 32]), first);
    }

    #[test]
    fn strip_catalog_and_item_filter_block_native_tools() {
        let stripped = strip_model_catalog(json!({
            "models": [{"slug": "gpt-6-luna", "shell_type": "shell_command",
                "tool_mode": "auto", "apply_patch_tool_type": "freeform",
                "experimental_supported_tools": ["apply_patch"], "supports_search_tool": true,
                "multi_agent_version": "v2"}]
        }))
        .expect("valid catalog");
        let m = &stripped["models"][0];
        assert_eq!(m["shell_type"], "disabled");
        assert_eq!(m["tool_mode"], "direct");
        assert!(m["apply_patch_tool_type"].is_null());
        assert_eq!(m["experimental_supported_tools"], json!([]));
        assert_eq!(m["supports_search_tool"], false);
        assert_eq!(m["multi_agent_version"], "disabled");
        assert!(matches!(
            strip_model_catalog(json!({"models": []})),
            Err(E::PolicyUnsupported)
        ));
        assert!(allowed_item_type(&json!({"type": "agentMessage"})));
        assert!(!allowed_item_type(&json!({"type": "commandExecution"})));
        assert!(!allowed_item_type(&json!({"type": "mcpToolCall"})));
    }

    /// Runs an explicit Code Mode role turn on stock `codex app-server` with an
    /// explicit test Login (no global env mutation) and real Grant/Bridge/Helper.
    #[allow(
        dead_code,
        clippy::too_many_arguments,
        reason = "Invoked by codemode_supervisor_and_bridges integration test"
    )]
    pub(crate) async fn run_codemode_with_test_login(
        host: &super::super::super::Harnesses,
        exe: &Path,
        auth_path: &Path,
        request: sakti_runtime_contract::RunRequest,
        config: super::super::super::toolkits::codemode::port::CodemodePortConfig,
        tx: tokio::sync::mpsc::Sender<sakti_runtime_contract::RunEvent>,
        stop: watch::Receiver<bool>,
    ) -> Result<RunCompletion, RunFailure> {
        let pre = |e| fail(e, false);
        let login = Login::read(auth_path).map_err(pre)?;
        let rec = super::super::super::registry::get("codex").ok_or_else(|| pre(E::Unavailable))?;
        let grant = super::super::super::toolkits::test_codemode_grant(
            host,
            &request.attempt_id,
            request.selection.clone(),
            config,
        );
        if !grant.claim(&request) {
            return Err(pre(E::PolicyUnsupported));
        }
        grant.bind_stop(stop.clone());
        let request = grant
            .prepare_notifications(request)
            .await
            .map_err(|_| pre(E::Protocol))?;
        let prompt = super::super::super::turn::text_input(&request, &host.root()).map_err(pre)?;
        let role = roles::Route::admit(&request, rec, Some(grant.as_ref())).map_err(pre)?;
        let input = Input {
            capture: None,
            config: &request.selection.configuration,
            role,
            prompt,
            tx: &tx,
        };
        exchange_with_login(
            &host.root(),
            &request.cwd,
            rec,
            exe,
            &login,
            Some(&input),
            stop.clone(),
            stop,
            Tools::Codemode(&grant),
        )
        .await?
        .completion
        .ok_or_else(|| fail(E::Protocol, true))
    }

    #[allow(dead_code, reason = "Invoked by harnesses_service integration test")]
    pub(crate) async fn assert_role_runner_guards() {
        let base = std::env::temp_dir().join(format!("sakti-codex-role-{}", Uuid::new_v4()));
        fs::DirBuilder::new().mode(0o700).create(&base).unwrap();
        let base = base.canonicalize().unwrap();
        let (root, cwd) = (base.join("root"), base.join("cwd"));
        for dir in [&root, &cwd] {
            fs::DirBuilder::new().mode(0o700).create(dir).unwrap();
        }
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"none"}"#);
        let payload = URL_SAFE_NO_PAD.encode(
            br#"{"exp":4102444800,"https://api.openai.com/auth":{"chatgpt_account_id":"ws","chatgpt_user_id":"usr"}}"#,
        );
        let jwt = format!("{header}.{payload}.sig");
        let auth = base.join("auth.json");
        fs::write(
            &auth,
            json!({"auth_mode":"chatgpt","last_refresh":"2026-01-01T00:00:00Z",
                "tokens":{"account_id":"ws","id_token":jwt,"access_token":jwt,"refresh_token":"x"}})
            .to_string(),
        )
        .unwrap();
        fs::set_permissions(&auth, fs::Permissions::from_mode(0o600)).unwrap();
        let login = Login::read(&auth).unwrap();

        assert_eq!(login.auth["tokens"]["refresh_token"], "");
        let expired = URL_SAFE_NO_PAD.encode(br#"{"exp":1,"https://api.openai.com/auth":{"chatgpt_account_id":"ws","chatgpt_user_id":"usr"}}"#);
        let mut old = login.auth.clone();
        old["tokens"]["access_token"] = json!(format!("{header}.{expired}.sig"));
        fs::write(&auth, old.to_string()).unwrap();
        assert!(matches!(Login::read(&auth), Err(E::AuthRequired)));

        let script = base.join("fake-codex");
        fs::write(
            &script,
            r#"#!/usr/bin/env python3
import json, os, sys
from pathlib import Path
mode = Path(sys.argv[0]).with_suffix(".mode").read_text().strip()
if sys.argv[1:] == ["debug", "models", "--bundled"]:
    print(json.dumps({"models": [{"slug": "gpt-6-luna", "shell_type": "shell_command",
        "tool_mode": "auto", "apply_patch_tool_type": "freeform",
        "experimental_supported_tools": ["apply_patch"], "supports_search_tool": True,
        "multi_agent_version": "v2"}]}))
    sys.exit(0)
def send(o):
    sys.stdout.write(json.dumps(o) + "\n")
    sys.stdout.flush()
for line in sys.stdin:
    m = json.loads(line)
    meth, mid, p = m.get("method"), m.get("id"), m.get("params") or {}
    if meth == "initialize":
        assert "--strict-config" in sys.argv
        send({"id": mid, "result": {"codexHome": "/bad" if mode == "home" else os.environ["CODEX_HOME"],
            "platformFamily": "unix", "platformOs": "linux",
            "userAgent": "" if mode == "bad_server" else "codex/0.174.0 (fixture)"}})
        if mode == "config_warning":
            send({"method": "configWarning", "params": {"summary": "unrecognized setting"}})
    elif meth == "account/read":
        send({"id": mid, "result": {"account": {"type": "chatgpt"}, "requiresOpenaiAuth": True,
            "userId": "other" if mode == "auth" else "usr",
            "workspaceRouting": {"chatgptAccountId": "ws"}}})
    elif meth == "model/list":
        send({"id": mid, "result": {"data": [{"id": "gpt-6-luna", "displayName": "Luna", "hidden": False,
            "supportedReasoningEfforts": [{"reasoningEffort": "low"}]}], "nextCursor": None}})
    elif meth == "config/read":
        assert p.get("includeLayers") is True
        session_cfg = {}
        for i, arg in enumerate(sys.argv):
            if arg == "-c":
                key, v = sys.argv[i + 1].split("=", 1)
                node = session_cfg
                parts = key.split(".")
                for part in parts[:-1]:
                    node = node.setdefault(part, {})
                node[parts[-1]] = json.loads(v)
        cfg = json.loads(json.dumps(session_cfg))
        if mode == "hooks":
            cfg["features"]["hooks"] = True
        # Simulate real Codex 0.174.0/0.176.0 ToolsV2 projection omitting
        # tools.update_plan and tools.experimental_request_user_input from config.tools.
        cfg["tools"] = {"web_search": None}
        origin_meta = {"name": {"type": "sessionFlags"}, "version": "sha256:fixture"}
        origins = {
            "tools.update_plan.enabled": origin_meta,
            "tools.experimental_request_user_input.enabled": origin_meta,
        }
        layers = [{"name": {"type": "sessionFlags"}, "version": "sha256:fixture", "config": session_cfg}]
        if mode == "tool_override":
            layers.insert(0, {
                "name": {"type": "legacyManagedConfigTomlFromFile", "file": "/etc/codex/managed_config.toml"},
                "version": "sha256:managed",
                "config": {"tools": {"update_plan": {"enabled": True}}},
            })
            origins["tools.update_plan.enabled"] = {
                "name": {"type": "legacyManagedConfigTomlFromFile", "file": "/etc/codex/managed_config.toml"},
                "version": "sha256:managed",
            }
        elif mode == "missing_layers":
            layers = []
            origins = {}
        send({"id": mid, "result": {"config": cfg, "origins": origins, "layers": layers}})
    elif meth == "thread/start":
        cfg = p["config"]
        cat = json.loads(Path(cfg["model_catalog_json"]).read_text())
        assert cat["models"][0]["shell_type"] == "disabled" and cfg["web_search"] == "disabled"
        sb = {"type": "dangerFullAccess"} if mode == "sandbox" else {"type": "readOnly", "networkAccess": False}
        send({"id": mid, "result": {"thread": {"id": "t1", "cwd": p["cwd"], "ephemeral": True},
            "cwd": p["cwd"], "model": p["model"] or "gpt-6-luna", "modelProvider": "openai",
            "reasoningEffort": "low", "approvalPolicy": "never", "approvalsReviewer": "user", "sandbox": sb}})
    elif meth == "turn/start":
        send({"id": mid, "result": {"turn": {"id": "u1", "status": "inProgress"}}})
        if mode == "tool":
            send({"method": "item/started", "params": {"threadId": "t1", "turnId": "u1", "item": {"type": "commandExecution"}}})
            continue
        if mode == "req":
            send({"id": 9, "method": "item/commandExecution/requestApproval", "params": {"threadId": "t1"}})
            continue
        if mode == "turn_failed":
            send({"method": "turn/completed", "params": {"threadId": "t1", "turn": {"id": "u1", "status": "failed", "error": {"message": "upstream overloaded"}}}})
            continue
        if mode == "turn_interrupted":
            send({"method": "turn/completed", "params": {"threadId": "t1", "turn": {"id": "u1", "status": "interrupted", "error": None}}})
            continue
        send({"method": "account/rateLimits/updated", "params": {"rateLimits": {}, "extra": 1}})
        send({"method": "item/agentMessage/delta", "params": {"threadId": "t1", "turnId": "u1", "itemId": "m1", "delta": "ACK"}})
        send({"method": "turn/completed", "params": {"threadId": "t1", "turn": {"id": "u1", "status": "completed", "error": None}}})
"#,
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        let mode_file = script.with_extension("mode");
        let rec = super::super::super::registry::get("codex").unwrap();
        let (_stop_tx, stop) = watch::channel(false);
        let config = AgentConfiguration {
            agent_id: "codex".into(),
            model: Some("gpt-6-luna".into()),
            options: BTreeMap::from([("reasoning_effort".into(), "low".into())]),
        };

        fs::write(&mode_file, "ok").unwrap();
        let probed = exchange_with_login(
            &root,
            &cwd,
            rec,
            &script,
            &login,
            None,
            stop.clone(),
            stop.clone(),
            Tools::Disabled,
        )
        .await
        .expect("probe succeeds");
        assert_eq!(probed.descriptor.models[0].model_id, "gpt-6-luna");
        let (tx, mut rx) = mpsc::channel(4);
        let input = Input {
            capture: None,
            config: &config,
            role: Some(roles::Route::Verify),
            prompt: json!([{"type": "text", "text": "Reply ACK."}]),
            tx: &tx,
        };
        exchange_with_login(
            &root,
            &cwd,
            rec,
            &script,
            &login,
            Some(&input),
            stop.clone(),
            stop.clone(),
            Tools::Disabled,
        )
        .await
        .expect("restricted turn succeeds");
        assert!(matches!(rx.recv().await, Some(RunEvent::TextDelta(t)) if t == "ACK"));
        assert!(fs::read_dir(login_homes(&root)).unwrap().next().is_none());

        for (mode, expected) in [
            ("home", (E::PolicyUnsupported, D::NotDispatched)),
            ("auth", (E::AuthRequired, D::NotDispatched)),
            ("bad_server", (E::Protocol, D::NotDispatched)),
            ("config_warning", (E::PolicyUnsupported, D::NotDispatched)),
            ("sandbox", (E::PolicyUnsupported, D::NotDispatched)),
            ("hooks", (E::PolicyUnsupported, D::NotDispatched)),
            ("tool_override", (E::PolicyUnsupported, D::NotDispatched)),
            ("missing_layers", (E::PolicyUnsupported, D::NotDispatched)),
            ("tool", (E::PolicyUnsupported, D::Dispatched)),
            ("req", (E::PolicyUnsupported, D::Dispatched)),
            ("turn_failed", (E::ProviderFailed, D::Dispatched)),
            ("turn_interrupted", (E::Cancelled, D::Dispatched)),
        ] {
            fs::write(&mode_file, mode).unwrap();
            let (tx, _rx) = mpsc::channel(4);
            let input = Input {
                capture: None,
                config: &config,
                role: Some(roles::Route::Plan),
                prompt: json!([{"type": "text", "text": "Reply ACK."}]),
                tx: &tx,
            };
            let err = exchange_with_login(
                &root,
                &cwd,
                rec,
                &script,
                &login,
                Some(&input),
                stop.clone(),
                stop.clone(),
                Tools::Disabled,
            )
            .await
            .err()
            .expect("must fail");
            assert_eq!((err.code, err.dispatch), expected, "mode {mode}");
        }
        let _ = fs::remove_dir_all(&base);
    }
}
