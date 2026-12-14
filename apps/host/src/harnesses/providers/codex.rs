use super::super::{
    disk,
    installation::Active,
    launch,
    process::Tree,
    registry::Record,
    roles,
    session::{Input, Ready, fail, stopped},
    worker_rpc::{read_frame, send_frame},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sakti_protocol::{AgentAvailability, AgentDescriptor, AgentModel, AgentOption};
use sakti_runtime_contract::{RunCompletion, RunErrorCode as E, RunEvent, RunFailure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::{self, Read},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, BufReader},
    process::{ChildStdin, ChildStdout, Command},
    sync::watch,
    time::timeout,
};
use uuid::Uuid;

const CODEX_OPTION: &str = "reasoning_effort";
const RPC_BUDGET: usize = 8 * 1024 * 1024;
const CATALOG_LIMIT: usize = 4 * 1024 * 1024;
const REPLY_LIMIT: usize = 32 * 1024;

// Registry bridge only for ACP; Plan and Verify use stock `codex app-server` below.
pub(super) fn prepare(c: &mut Command) {
    c.env("NO_COLOR", "1");
}

pub(crate) fn login_homes(root: &Path) -> PathBuf {
    root.join("harnesses/codex/login-homes")
}

// Called with the Host data lock, after owned process scopes are reaped.
pub(in super::super) fn clean_login_homes(root: &Path) -> io::Result<()> {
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

/// Shared managed `@openai/codex` native binary locator for Worker and read-only roles.
pub(crate) fn locate_managed(
    dir: &Path,
    entry: &Path,
    receipt: &Value,
    version: &str,
) -> Option<PathBuf> {
    let platform = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        _ => return None,
    };
    let modules = dir.join("node_modules");
    let bridge = modules.join("@agentclientprotocol/codex-acp");
    let manifest = |p: &Path| disk::read::<Value>(p, 256 * 1024).ok();
    let package = manifest(&bridge.join("package.json"))?;
    let cli = manifest(&modules.join("@openai/codex/package.json"))?;
    let native = modules.join(format!("@openai/codex-linux-{platform}"));
    let build = manifest(&native.join("package.json"))?;
    let sri = receipt["integrity"].as_str()?;
    if !sri.starts_with("sha512-")
        || sri.len() != 95
        || entry.canonicalize().ok()? != bridge.join("dist/index.js")
        || package["name"] != "@agentclientprotocol/codex-acp"
        || package["version"] != version
        || cli["name"] != "@openai/codex"
        || cli["version"] != "0.176.0"
        || build["name"] != "@openai/codex"
        || build["version"] != format!("0.176.0-linux-{platform}")
    {
        return None;
    }
    Some(native.join(format!(
        "vendor/{}-unknown-linux-musl/bin/codex",
        std::env::consts::ARCH
    )))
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
        let auth: Value = serde_json::from_slice(&bytes).map_err(|_| E::AuthRequired)?;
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
            serde_json::from_slice(&bytes).map_err(|_| E::AuthRequired)
        };
        let id = claim("id_token")?;
        let access = claim("access_token")?;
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

    pub(crate) fn account_matches(&self, response: &Value) -> bool {
        response["account"]["type"] == "chatgpt"
            && response["requiresOpenaiAuth"] == true
            && response["userId"] == self.user
            && (response["workspaceRouting"].is_null()
                || response["workspaceRouting"]["chatgptAccountId"] == self.workspace)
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

fn strip_model_catalog(mut catalog: Value) -> Result<Value, E> {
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

async fn prepare_stripped_catalog(exe: &Path, home: &Path) -> Result<PathBuf, E> {
    let mut cmd = Command::new(exe);
    cmd.args(["debug", "models", "--bundled"])
        .current_dir(home)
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

fn is_notification(frame: &Value, method: &str) -> bool {
    frame["method"] == method
        && frame.get("id").is_none()
        && frame.get("result").is_none()
        && frame.get("error").is_none()
        && frame.get("jsonrpc").is_none_or(|v| v == "2.0")
}

pub(crate) fn reply(frame: &Value, id: u64) -> Result<&Value, E> {
    if frame["id"].as_u64() != Some(id) || frame.get("method").is_some() {
        return Err(E::Protocol);
    }
    match (frame.get("result"), frame.get("error")) {
        (Some(result), None) if result.is_object() => Ok(result),
        (None, Some(error)) if error["code"].as_i64() == Some(-32000) => Err(E::AuthRequired),
        _ => Err(E::Protocol),
    }
}

async fn next_frame(
    stdout: &mut BufReader<ChildStdout>,
    remaining: &mut usize,
) -> Result<Value, E> {
    let (frame, bytes) = read_frame(stdout, *remaining, true).await?;
    *remaining = remaining.checked_sub(bytes + 1).ok_or(E::Protocol)?;
    Ok(frame)
}

async fn rpc_call(
    stdin: &mut ChildStdin,
    stdout: &mut BufReader<ChildStdout>,
    remaining: &mut usize,
    id: u64,
    method: &str,
    params: Value,
) -> Result<Value, E> {
    send_frame(
        stdin,
        &json!({"id": id, "method": method, "params": params}),
    )
    .await?;
    let mut started: Option<String> = None;
    loop {
        let frame = next_frame(stdout, remaining).await?;
        if frame.get("id").is_some() {
            let result = reply(&frame, id)?;
            if started
                .as_deref()
                .is_some_and(|tid| result["thread"]["id"] != tid)
            {
                return Err(E::Protocol);
            }
            return Ok(result.clone());
        }
        match frame["method"].as_str() {
            Some("account/rateLimits/updated")
                if is_notification(&frame, "account/rateLimits/updated") => {}
            Some("account/updated" | "remoteControl/status/changed" | "configWarning") => {}
            Some("skills/changed") if method == "account/read" && frame["params"] == json!({}) => {}
            Some("thread/started") if method == "thread/start" && started.is_none() => {
                started = Some(
                    short_token(&frame["params"]["thread"]["id"], 256)
                        .ok_or(E::Protocol)?
                        .to_owned(),
                );
            }
            _ => return Err(E::Protocol),
        }
    }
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

fn allowed_item_type(item: &Value) -> bool {
    matches!(
        item["type"].as_str(),
        Some("userMessage" | "agentMessage" | "reasoning")
    )
}

/// Runs a probe (`input == None`) or a restricted read-only Plan/Verify turn on stock `codex app-server`.
pub(in super::super) async fn exchange(
    root: &Path,
    cwd: &Path,
    rec: &Record,
    exe: &Path,
    input: Option<&Input<'_>>,
    stop: watch::Receiver<bool>,
    shutdown: watch::Receiver<bool>,
) -> Result<Ready, RunFailure> {
    let pre = |e| fail(e, false);
    if *stop.borrow() || *shutdown.borrow() {
        return Err(pre(E::Cancelled));
    }
    let login = Login::configured().map_err(pre)?;
    exchange_with_login(root, cwd, rec, exe, &login, input, stop, shutdown).await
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
    let catalog_path = if input.is_some() {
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
            "--listen",
            "stdio://",
            "-c",
            "cli_auth_credentials_store=\"file\"",
        ])
        .env("CODEX_HOME", &codex_home)
        .env("HOME", &home.0)
        .env("NO_COLOR", "1");

    let mut tree = Tree::managed(command, root, None).map_err(pre)?;
    let mut stdin = tree.child.stdin.take().expect("piped stdin");
    let mut stdout = BufReader::new(tree.child.stdout.take().expect("piped stdout"));
    let sent = AtomicBool::new(false);
    let mut remaining = RPC_BUDGET;
    let mut active_turn: Option<(String, String)> = None;

    let task = async {
        let (descriptor, models, effort) = timeout(Duration::from_secs(15), async {
            tree.verify()?;
            let init = rpc_call(
                &mut stdin,
                &mut stdout,
                &mut remaining,
                1,
                "initialize",
                json!({
                    "clientInfo": {"name": "sakti-host", "version": env!("CARGO_PKG_VERSION")},
                    "capabilities": {"experimentalApi": false}
                }),
            )
            .await?;
            if init["platformOs"] != "linux"
                || init["platformFamily"] != "unix"
                || init["codexHome"] != json!(&codex_home)
            {
                return Err(E::PolicyUnsupported);
            }
            send_frame(&mut stdin, &json!({"method": "initialized", "params": {}})).await?;
            let account = rpc_call(
                &mut stdin,
                &mut stdout,
                &mut remaining,
                2,
                "account/read",
                json!({"refreshToken": false}),
            )
            .await?;
            if !login.account_matches(&account) {
                return Err(E::AuthRequired);
            }
            let catalog = rpc_call(
                &mut stdin,
                &mut stdout,
                &mut remaining,
                3,
                "model/list",
                json!({"includeHidden": false, "limit": 128}),
            )
            .await?;
            let models = catalog["data"]
                .as_array()
                .filter(|v| v.len() <= 128)
                .ok_or(E::Protocol)?
                .clone();
            if !catalog["nextCursor"].is_null() {
                return Err(E::UnsupportedConfiguration);
            }
            let descriptor = descriptor_from_models(rec, &models)?;
            let effort =
                if let Some(input) = input {
                    if input.config.options.keys().any(|k| k != CODEX_OPTION)
                        || input.config.model.as_ref().is_some_and(|m| {
                            !descriptor.models.iter().any(|row| &row.model_id == m)
                        })
                    {
                        return Err(E::UnsupportedConfiguration);
                    }
                    input.config.options.get(CODEX_OPTION).cloned()
                } else {
                    None
                };
            Ok::<_, E>((descriptor, models, effort))
        })
        .await
        .map_err(|_| E::Timeout)??;

        let Some(input) = input else {
            return Ok(Ready {
                descriptor,
                completion: None,
            });
        };

        let mut cfg = json!({
            "model_catalog_json": catalog_path.as_deref().ok_or(E::PolicyUnsupported)?,
            "features": {
                "shell_tool": false, "view_image": false, "multi_agent": false,
                "multi_agent_v2": false, "hooks": false, "plugins": false,
                "apps": false, "goals": false
            },
            "agents": {"enabled": false},
            "mcp_servers": {},
            "web_search": "disabled",
            "tools": {
                "update_plan": {"enabled": false},
                "experimental_request_user_input": {"enabled": false}
            }
        });
        if let Some(level) = effort.as_deref() {
            cfg["model_reasoning_effort"] = json!(level);
        }

        let (tid, selected_model, selected_effort) = timeout(Duration::from_secs(15), async {
            let opened = rpc_call(
                &mut stdin,
                &mut stdout,
                &mut remaining,
                4,
                "thread/start",
                json!({
                    "cwd": cwd, "model": input.config.model, "modelProvider": "openai",
                    "ephemeral": true, "approvalPolicy": "never", "approvalsReviewer": "user",
                    "sandbox": "read-only", "config": cfg
                }),
            )
            .await?;
            let tid = short_token(&opened["thread"]["id"], 256)
                .ok_or(E::Protocol)?
                .to_owned();
            if opened["approvalPolicy"] != "never"
                || opened["approvalsReviewer"] != "user"
                || opened["sandbox"]["type"] != "readOnly"
                || opened["sandbox"]["networkAccess"] == true
                || opened["modelProvider"] != "openai"
                || opened["cwd"] != json!(cwd)
                || opened["thread"]["cwd"] != json!(cwd)
                || opened["thread"]["ephemeral"] != true
            {
                return Err(E::PolicyUnsupported);
            }
            let selected = short_token(&opened["model"], 256)
                .ok_or(E::Protocol)?
                .to_owned();
            let mut matching = models
                .iter()
                .filter(|row| row["id"] == selected && row["hidden"] == false);
            let current = matching.next().ok_or(E::UnsupportedConfiguration)?;
            if matching.next().is_some()
                || input
                    .config
                    .model
                    .as_deref()
                    .is_some_and(|want| want != selected)
                || effort.as_deref().is_some_and(|want| {
                    opened["reasoningEffort"].as_str() != Some(want)
                        || !current["supportedReasoningEfforts"]
                            .as_array()
                            .is_some_and(|values| {
                                values
                                    .iter()
                                    .any(|v| v["reasoningEffort"].as_str() == Some(want))
                            })
                })
            {
                return Err(E::UnsupportedConfiguration);
            }
            Ok::<_, E>((tid, selected, opened["reasoningEffort"].clone()))
        })
        .await
        .map_err(|_| E::Timeout)??;

        let items = input
            .prompt
            .as_array()
            .ok_or(E::Protocol)?
            .iter()
            .map(|item| {
                item["text"]
                    .as_str()
                    .map(|text| json!({"type": "text", "text": text, "text_elements": []}))
                    .ok_or(E::Protocol)
            })
            .collect::<Result<Vec<_>, _>>()?;
        if input.role.is_some() {
            roles::private_empty(cwd)?;
        }
        tree.verify()?;
        sent.store(true, Ordering::Release);
        send_frame(
            &mut stdin,
            &json!({
                "id": 5,
                "method": "turn/start",
                "params": {
                    "threadId": tid, "cwd": cwd, "model": selected_model,
                    "effort": selected_effort, "approvalPolicy": "never",
                    "approvalsReviewer": "user", "sandboxPolicy": {"type": "readOnly"},
                    "input": items
                }
            }),
        )
        .await?;

        let mut announced: Option<String> = None;
        let turn_id = loop {
            let frame = timeout(
                Duration::from_secs(15),
                next_frame(&mut stdout, &mut remaining),
            )
            .await
            .map_err(|_| E::Timeout)??;
            if frame.get("id").is_some() {
                if frame["id"].as_u64() != Some(5) || frame.get("method").is_some() {
                    return Err(E::PolicyUnsupported);
                }
                let result = reply(&frame, 5)?;
                let key = short_token(&result["turn"]["id"], 256)
                    .ok_or(E::Protocol)?
                    .to_owned();
                if result["turn"]["status"] != "inProgress"
                    || announced.as_deref().is_some_and(|v| v != key)
                {
                    return Err(E::Protocol);
                }
                break key;
            }
            match frame["method"].as_str() {
                Some("account/rateLimits/updated")
                    if is_notification(&frame, "account/rateLimits/updated") => {}
                Some("configWarning") => {}
                Some("thread/started") if frame["params"]["thread"]["id"] == tid => {}
                Some("turn/started")
                    if announced.is_none() && frame["params"]["threadId"] == tid =>
                {
                    announced = Some(
                        short_token(&frame["params"]["turn"]["id"], 256)
                            .ok_or(E::Protocol)?
                            .to_owned(),
                    );
                }
                Some("thread/status/changed" | "mcpServer/startupStatus/updated")
                    if frame["params"]["threadId"] == tid => {}
                _ => return Err(E::Protocol),
            }
        };
        active_turn = Some((tid.clone(), turn_id.clone()));

        let mut total = 0usize;
        let mut nonblank = false;
        loop {
            let msg = timeout(
                Duration::from_secs(45),
                next_frame(&mut stdout, &mut remaining),
            )
            .await
            .map_err(|_| E::Timeout)??;
            if msg.get("id").is_some() || msg.get("result").is_some() || msg.get("error").is_some()
            {
                return Err(E::PolicyUnsupported);
            }
            let method = msg["method"].as_str().ok_or(E::Protocol)?;
            if method == "configWarning" || is_notification(&msg, "account/rateLimits/updated") {
                continue;
            }
            let p = &msg["params"];
            if p["threadId"] != tid || p.get("turnId").is_some_and(|v| v != &json!(turn_id)) {
                return Err(E::Protocol);
            }
            match method {
                "turn/started" if announced.is_none() && p["turn"]["id"] == turn_id => {
                    announced = Some(turn_id.clone());
                }
                "turn/completed"
                    if p["turn"]["id"] == turn_id
                        && p["turn"]["status"] == "completed"
                        && p["turn"]["error"].is_null() =>
                {
                    return if nonblank {
                        Ok(Ready {
                            descriptor,
                            completion: Some(RunCompletion {
                                provider_session_id: None,
                            }),
                        })
                    } else {
                        Err(E::Protocol)
                    };
                }
                "item/agentMessage/delta" if p["turnId"] == turn_id => {
                    let _ = short_token(&p["itemId"], 256).ok_or(E::Protocol)?;
                    let delta = p["delta"].as_str().ok_or(E::Protocol)?;
                    total = total.saturating_add(delta.len());
                    if total > REPLY_LIMIT {
                        return Err(E::ReplyTooLarge);
                    }
                    nonblank |= !delta.trim().is_empty();
                    if !delta.is_empty() {
                        input
                            .tx
                            .send(RunEvent::TextDelta(delta.to_owned()))
                            .await
                            .map_err(|_| E::Protocol)?;
                    }
                }
                "item/started" | "item/completed" if p["turnId"] == turn_id => {
                    if !allowed_item_type(&p["item"]) {
                        return Err(E::PolicyUnsupported);
                    }
                }
                "item/reasoning/textDelta"
                | "item/reasoning/summaryTextDelta"
                | "item/reasoning/summaryPartAdded"
                    if p["turnId"] == turn_id => {}
                "thread/status/changed"
                | "thread/tokenUsage/updated"
                | "thread/name/updated"
                | "mcpServer/startupStatus/updated" => {}
                m if m.starts_with("item/commandExecution/")
                    || m.starts_with("item/fileChange/")
                    || m.starts_with("item/mcpToolCall/")
                    || m.starts_with("item/webSearch/") =>
                {
                    return Err(E::PolicyUnsupported);
                }
                _ => return Err(E::Protocol),
            }
        }
    };

    let result = tokio::select! {
        biased;
        _ = stopped(stop) => Err(E::Cancelled),
        _ = stopped(shutdown) => Err(E::Cancelled),
        r = timeout(Duration::from_secs(180), task) => r.unwrap_or(Err(E::Timeout)),
    };

    if matches!(result, Err(E::Cancelled) | Err(E::Timeout))
        && let Some((tid, turn_id)) = active_turn
    {
        let _ = timeout(
            Duration::from_secs(2),
            send_frame(
                &mut stdin,
                &json!({"id": 6, "method": "turn/interrupt", "params": {"threadId": tid, "turnId": turn_id}}),
            ),
        )
        .await;
    }
    drop((stdin, stdout));
    let was_sent = sent.load(Ordering::Acquire);
    tree.reap().await.map_err(|e| fail(e, was_sent))?;
    drop(home);
    result.map_err(|e| fail(e, was_sent))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use sakti_protocol::AgentConfiguration;
    use sakti_runtime_contract::DispatchState as D;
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
        assert!(login.account_matches(&account));
        login.workspace = "workspace-b".into();
        assert!(!login.account_matches(&account));
        assert_ne!(login.bind([1; 32]), first);
        login.workspace = "workspace-a".into();
        login.user = "user-b".into();
        assert!(!login.account_matches(&account));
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
            br#"{"https://api.openai.com/auth":{"chatgpt_account_id":"ws","chatgpt_user_id":"usr"}}"#,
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
        send({"id": mid, "result": {"codexHome": "/bad" if mode == "home" else os.environ["CODEX_HOME"],
            "platformFamily": "unix", "platformOs": "linux"}})
    elif meth == "account/read":
        send({"id": mid, "result": {"account": {"type": "chatgpt"}, "requiresOpenaiAuth": True,
            "userId": "other" if mode == "auth" else "usr",
            "workspaceRouting": {"chatgptAccountId": "ws"}}})
    elif meth == "model/list":
        send({"id": mid, "result": {"data": [{"id": "gpt-6-luna", "displayName": "Luna", "hidden": False,
            "supportedReasoningEfforts": [{"reasoningEffort": "low"}]}], "nextCursor": None}})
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
        )
        .await
        .expect("probe succeeds");
        assert_eq!(probed.descriptor.models[0].model_id, "gpt-6-luna");
        let (tx, mut rx) = mpsc::channel(4);
        let input = Input {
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
        )
        .await
        .expect("restricted turn succeeds");
        assert!(matches!(rx.recv().await, Some(RunEvent::TextDelta(t)) if t == "ACK"));
        assert!(fs::read_dir(login_homes(&root)).unwrap().next().is_none());

        for (mode, expected) in [
            ("home", (E::PolicyUnsupported, D::NotDispatched)),
            ("auth", (E::AuthRequired, D::NotDispatched)),
            ("sandbox", (E::PolicyUnsupported, D::NotDispatched)),
            ("tool", (E::PolicyUnsupported, D::Dispatched)),
            ("req", (E::PolicyUnsupported, D::Dispatched)),
        ] {
            fs::write(&mode_file, mode).unwrap();
            let (tx, _rx) = mpsc::channel(4);
            let input = Input {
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
            )
            .await
            .err()
            .expect("must fail");
            assert_eq!((err.code, err.dispatch), expected, "mode {mode}");
        }
        let _ = fs::remove_dir_all(&base);
    }
}
