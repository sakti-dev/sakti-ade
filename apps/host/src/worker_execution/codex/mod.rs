//! Codex Workers speak app-server directly. Workers using a configured login
//! prefer the installed CLI and can use the verified managed runtime.
use crate::{
    harnesses::{
        Harnesses,
        worker_rpc::{self as rpc, CodexLogin, NativeSpec, Rpc, Spec, manifest, token},
    },
    worker_execution::{
        WorkerPort, WorkerRun,
        native_resume::{Verified, codex as resume, evidence},
    },
    worker_runtime_contract::{Enforcement, ProviderCapability},
};
use sakti_runtime_contract::RunErrorCode as E;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

const OPTION: &str = "reasoning_effort";

const SPEC: Spec = Spec {
    id: "codex",
    version: "2.14.0",
    option: OPTION,
    enforcement: Enforcement::Native,
    locate,
    credential: "OPENAI_API_KEY",
    configure: |cmd, home, key| {
        let private = home.join(".codex");
        fs::create_dir(&private).map_err(|_| E::Unavailable)?;
        cmd.arg("app-server").env("CODEX_HOME", &private);
        // The app-server does not use CLI environment login. No interactive auth,
        // account database, user profile, or provider session is imported.
        let mut out = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(private.join("auth.json"))
            .map_err(|_| E::AuthRequired)?;
        out.write_all(json!({"OPENAI_API_KEY":key}).to_string().as_bytes())
            .map_err(|_| E::AuthRequired)?;
        Ok(())
    },
    exchange: |wire, run, prompt| Box::pin(turn(wire, run, prompt, None)),
};

const NATIVE: NativeSpec = NativeSpec {
    base: &SPEC,
    configure: |cmd, home, key, store| {
        (SPEC.configure)(cmd, home, key)?;
        // Only the rollout tree survives. Auth, state DB, history, caches
        // and config belong to this disposable CODEX_HOME, never the store.
        std::os::unix::fs::symlink(store, home.join(".codex/sessions"))
            .map_err(|_| E::PolicyUnsupported)
    },
    exchange: |wire, run, prompt, store| Box::pin(turn(wire, run, prompt, Some(store))),
};

pub(crate) fn native_port(harnesses: Harnesses, store: PathBuf) -> WorkerPort {
    rpc::native_port(harnesses, &NATIVE, store)
}

pub(crate) fn native_verified(harnesses: &Harnesses, run: &WorkerRun) -> Option<Verified> {
    rpc::native_verified(harnesses, run, &SPEC)
}

const LOGIN: NativeSpec = NativeSpec {
    base: &SPEC,
    configure: |cmd, home, _, store| {
        let private = home.join(".codex");
        CodexLogin::configured()?.install(&private.join("auth.json"))?;
        cmd.arg("app-server")
            .args([
                "-c",
                "cli_auth_credentials_store=\"file\"",
                "-c",
                "features.goals=false",
            ])
            .env("CODEX_HOME", &private);
        std::os::unix::fs::symlink(store, private.join("sessions"))
            .map_err(|_| E::PolicyUnsupported)
    },
    exchange: |wire, run, prompt, store| Box::pin(turn(wire, run, prompt, Some(store))),
};

pub(crate) fn login_verified(harnesses: &Harnesses, run: &WorkerRun) -> Option<Verified> {
    rpc::codex_login_verified(harnesses, run, &SPEC)
}

pub(crate) fn login_port(harnesses: Harnesses, store: PathBuf) -> WorkerPort {
    rpc::codex_login_port(harnesses, &LOGIN, store)
}

pub(crate) fn capabilities(harnesses: &Harnesses) -> ProviderCapability {
    rpc::describe(harnesses, &SPEC)
}

pub(crate) fn managed(harnesses: Harnesses) -> WorkerPort {
    rpc::port(harnesses, &SPEC)
}

// @agentclientprotocol/codex-acp v2.14.0/src/CodexCli.ts delegates to
// @openai/codex/bin/codex.js. Resolve only that pinned launcher's Linux layout.
// The checked Active::npm_tree covers both packages and the native payload.
fn locate(dir: &Path, entry: &Path, receipt: &Value) -> Option<PathBuf> {
    let platform = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        _ => return None,
    };
    let modules = dir.join("node_modules");
    let bridge = modules.join("@agentclientprotocol/codex-acp");
    let package = manifest(&bridge.join("package.json"))?;
    let cli = manifest(&modules.join("@openai/codex/package.json"))?;
    let native = modules.join(format!("@openai/codex-linux-{platform}"));
    let build = manifest(&native.join("package.json"))?;
    let sri = receipt["integrity"].as_str()?;
    if !sri.starts_with("sha512-")
        || sri.len() != 95
        || entry.canonicalize().ok()? != bridge.join("dist/index.js")
        || package["name"] != "@agentclientprotocol/codex-acp"
        || package["version"] != SPEC.version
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

fn id(value: &Value) -> Result<&str, E> {
    value.as_str().filter(|s| token(s)).ok_or(E::Protocol)
}

fn reply(frame: &Value, number: u64) -> Result<&Value, E> {
    if frame["id"].as_u64() != Some(number) || frame.get("method").is_some() {
        return Err(E::Protocol);
    }
    match (frame.get("result"), frame.get("error")) {
        (Some(v), None) if v.is_object() => Ok(v),
        (None, Some(e)) if e["code"].as_i64() == Some(-32000) => Err(E::AuthRequired),
        _ => Err(E::Protocol),
    }
}

// Both supported servers can interleave sparse account metadata with a
// request, including *after* dispatch and before the turn/start response.
// Do not treat a request, reply, thread update or identity change as telemetry.
fn rate_limits(frame: &Value) -> bool {
    frame["method"] == "account/rateLimits/updated"
        && frame.get("jsonrpc").is_none_or(|v| v == "2.0")
        && frame.as_object().is_some_and(|v| {
            v.keys()
                .all(|key| matches!(key.as_str(), "jsonrpc" | "method" | "params"))
        })
        && frame["params"].as_object().is_some_and(|v| v.len() == 1)
        && frame["params"]["rateLimits"].is_object()
}

async fn call(wire: &mut Rpc<'_>, number: u64, method: &str, params: Value) -> Result<Value, E> {
    wire.send(&json!({"id":number,"method":method,"params":params}))
        .await?;
    let mut started = None;
    loop {
        let frame = wire.next().await?;
        if frame.get("id").is_some() {
            #[cfg(test)]
            if reply(&frame, number).is_err() {
                tracing::info!(
                    event = "conformance_provider_rpc",
                    stage = "codex_setup_reply",
                    method
                );
            }
            let result = reply(&frame, number)?;
            if started.is_some_and(|tid: String| result["thread"]["id"] != tid) {
                return Err(E::Protocol);
            }
            return Ok(result.clone());
        }
        match frame["method"].as_str() {
            Some("account/rateLimits/updated") if rate_limits(&frame) => {}
            Some("account/updated" | "remoteControl/status/changed")
                if method == "account/read" => {}
            Some("skills/changed") if method == "account/read" && frame["params"] == json!({}) => {}
            Some("account/updated" | "configWarning") if !wire.is_native() => {}
            Some("deprecationNotice") if method == "thread/resume" => {}
            Some("mcpServer/startupStatus/updated" | "thread/status/changed")
                if method == "thread/resume"
                    && frame["params"]["threadId"] == params["threadId"] => {}
            Some("thread/started")
                if matches!(method, "thread/start" | "thread/resume") && started.is_none() =>
            {
                if wire.is_native() && frame["params"]["thread"]["status"]["type"] != "idle" {
                    return Err(E::PolicyUnsupported);
                }
                started = Some(id(&frame["params"]["thread"]["id"])?.to_owned());
            }
            _ => {
                #[cfg(test)]
                tracing::info!(
                    event = "conformance_provider_rpc",
                    stage = "codex_setup",
                    method,
                    update = frame["method"].as_str().unwrap_or("unknown")
                );
                return Err(E::Protocol);
            }
        }
    }
}

async fn turn(
    wire: &mut Rpc<'_>,
    run: &WorkerRun,
    mut prompt: String,
    store: Option<&Path>,
) -> Result<(), E> {
    let mut restore = match store {
        Some(dir) => wire.native_open(run, dir).await?,
        None => None,
    };
    let c = &run.selection.configuration;
    let effort = c.options.get(OPTION);
    let init = call(
        wire,
        1,
        "initialize",
        json!({
            "clientInfo":{"name":"sakti-host","version":env!("CARGO_PKG_VERSION")},
            "capabilities":{"experimentalApi":false}
        }),
    )
    .await?;
    if init["platformOs"] != "linux"
        || init["platformFamily"] != "unix"
        || init["codexHome"] != json!(wire.home.join(".codex"))
    {
        return Err(E::PolicyUnsupported);
    }
    wire.send(&json!({"method":"initialized","params":{}}))
        .await?;
    let account = call(wire, 2, "account/read", json!({"refreshToken":false})).await?;
    let login = if account["account"]["type"] == "chatgpt" && store.is_some() {
        let login = CodexLogin::read(&wire.home.join(".codex/auth.json"))?;
        if !login.account_matches(&account) {
            return Err(E::AuthRequired);
        }
        wire.confirm_codex_runtime(run, &init["userAgent"]).await?;
        Some(login)
    } else {
        if account["account"]["type"] != "apiKey"
            || account["requiresOpenaiAuth"] != true
            || (store.is_some() && !account["workspaceRouting"].is_null())
        {
            return Err(E::AuthRequired);
        }
        None
    };
    // A thread/start echo alone is not proof that the selected model is offered.
    let catalog = call(
        wire,
        20,
        "model/list",
        json!({"includeHidden":false,"limit":128}),
    )
    .await?;
    let models = catalog["data"]
        .as_array()
        .filter(|v| v.len() <= 128)
        .ok_or(E::Protocol)?;
    if !catalog["nextCursor"].is_null() {
        return Err(E::UnsupportedConfiguration);
    }
    let mut config = json!({"mcp_servers":{}});
    if let Some(value) = effort {
        config["model_reasoning_effort"] = json!(value);
    }
    if let Some(dir) = store {
        restore = wire.resolve(run, dir, restore).await?;
    }
    let opened = if let Some(id) = restore.as_deref() {
        let mut frame = resume::restore(run, id).ok_or(E::PolicyUnsupported)?;
        call(wire, 3, "thread/resume", frame["params"].take()).await?
    } else {
        call(
            wire,
            3,
            "thread/start",
            json!({
                "cwd":run.cwd,"model":c.model,"modelProvider":"openai","ephemeral":store.is_none(),
                "approvalPolicy":"never","approvalsReviewer":"user","sandbox":"danger-full-access",
                "config":config
            }),
        )
        .await?
    };
    let tid = id(&opened["thread"]["id"])?;
    if opened["approvalPolicy"] != "never"
        || opened["approvalsReviewer"] != "user"
        || opened["sandbox"] != json!({"type":"dangerFullAccess"})
        || opened["modelProvider"] != "openai"
        || opened["cwd"] != json!(run.cwd)
        || opened["thread"]["cwd"] != json!(run.cwd)
        || (restore.is_none()
            && opened["thread"]["turns"]
                .as_array()
                .is_some_and(|v| !v.is_empty()))
    {
        return Err(E::PolicyUnsupported);
    }
    let selected = id(&opened["model"])?;
    let mut matching = models
        .iter()
        .filter(|row| row["id"] == selected && row["hidden"] == false);
    let current = matching.next().ok_or(E::UnsupportedConfiguration)?;
    if matching.next().is_some()
        || c.model.as_deref().is_some_and(|m| selected != m)
        || effort.is_some_and(|e| {
            opened["reasoningEffort"].as_str() != Some(e.as_str())
                || !current["supportedReasoningEfforts"]
                    .as_array()
                    .is_some_and(|values| {
                        values
                            .iter()
                            .any(|v| v["reasoningEffort"].as_str() == Some(e.as_str()))
                    })
        })
    {
        return Err(E::UnsupportedConfiguration);
    }
    if let Some(dir) = store {
        let thread = &opened["thread"];
        let awaiting_rollout = login.is_some()
            && restore.is_none()
            && evidence::missing(run, dir, tid)
            && std::fs::read_link(wire.home.join(".codex/sessions")).is_ok_and(|path| path == dir);
        if !resume::idle(thread, run, restore.as_deref().unwrap_or(tid))
            || thread["ephemeral"] != false
            || thread["modelProvider"] != "openai"
            || !(awaiting_rollout
                || evidence::codex_path(run, dir, wire.home, tid, &thread["path"]))
            || (restore.is_some() && !thread["turns"].as_array().is_some_and(|v| !v.is_empty()))
        {
            return Err(E::PolicyUnsupported);
        }
        let policy = evidence::policy(run, selected, opened["reasoningEffort"].as_str())
            .map(|policy| login.as_ref().map_or(policy, |auth| auth.bind(policy)));
        prompt = wire.prompt(run, dir, tid, policy, prompt).await?;
    }
    wire.dispatch(&json!({"id":4,"method":"turn/start","params":{
        "threadId":tid,"cwd":run.cwd,"model":selected,"effort":opened["reasoningEffort"],
        "approvalPolicy":"never","approvalsReviewer":"user","sandboxPolicy":{"type":"dangerFullAccess"},
        "input":[{"type":"text","text":prompt,"text_elements":[]}]
    }}), |frame| match frame["method"].as_str() {
        Some("thread/started") => frame["params"]["thread"]["id"] == tid
            && (store.is_none() || resume::idle(&frame["params"]["thread"], run, tid)),
        Some("thread/status/changed") => frame["params"]["threadId"] == tid
            && (store.is_none() || frame["params"]["status"]["type"] == "idle"),
        Some("mcpServer/startupStatus/updated") => frame["params"]["threadId"] == tid,
        Some("thread/tokenUsage/updated" | "thread/goal/cleared") if restore.is_some() =>
            frame["params"]["threadId"] == tid,
        Some("account/rateLimits/updated") => rate_limits(frame),
        _ => false,
    }).await?;
    #[cfg(test)]
    crate::worker_execution::conformance::sent();
    let mut announced: Option<String> = None;
    let turn_id = loop {
        let frame = wire.next().await?;
        if frame.get("id").is_some() {
            #[cfg(test)]
            if reply(&frame, 4).is_err() {
                tracing::info!(
                    event = "conformance_provider_rpc",
                    stage = "codex_turn_reply"
                );
            }
            let result = reply(&frame, 4)?;
            let key = id(&result["turn"]["id"])?;
            if result["turn"]["status"] != "inProgress"
                || announced.as_deref().is_some_and(|v| v != key)
            {
                return Err(E::Protocol);
            }
            break key.to_owned();
        }
        match frame["method"].as_str() {
            Some("account/rateLimits/updated") if rate_limits(&frame) => {}
            Some("thread/started") if frame["params"]["thread"]["id"] == tid => {}
            Some("turn/started") if announced.is_none() && frame["params"]["threadId"] == tid => {
                announced = Some(id(&frame["params"]["turn"]["id"])?.to_owned());
            }
            Some("thread/status/changed") if frame["params"]["threadId"] == tid => {}
            Some("mcpServer/startupStatus/updated") if frame["params"]["threadId"] == tid => {}
            Some("thread/tokenUsage/updated" | "thread/goal/cleared")
                if restore.is_some() && frame["params"]["threadId"] == tid => {}
            _ => {
                #[cfg(test)]
                tracing::info!(
                    event = "conformance_provider_rpc",
                    stage = "codex_turn_start",
                    method = frame["method"].as_str().unwrap_or("unknown")
                );
                return Err(E::Protocol);
            }
        }
    };
    wire.cancel =
        Some(json!({"id":5,"method":"turn/interrupt","params":{"threadId":tid,"turnId":turn_id}}));
    loop {
        let msg = wire.next().await?;
        if msg.get("id").is_some() || msg.get("result").is_some() || msg.get("error").is_some() {
            // No approval, elicitation, auth, file or tool requests are served.
            return Err(E::Protocol);
        }
        let p = &msg["params"];
        let method = msg["method"].as_str().ok_or(E::Protocol)?;
        if method == "configWarning" || rate_limits(&msg) {
            continue;
        }
        if restore.is_some()
            && p["threadId"] == tid
            && matches!(method, "thread/tokenUsage/updated" | "thread/goal/cleared")
        {
            continue;
        }
        if p["threadId"] != tid || p.get("turnId").is_some_and(|v| v != &json!(turn_id)) {
            #[cfg(test)]
            tracing::info!(
                event = "conformance_provider_rpc",
                stage = "codex_turn_mismatch",
                method
            );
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
                return Ok(());
            }
            "item/agentMessage/delta" if p["turnId"] == turn_id => {
                id(&p["itemId"])?;
                wire.visible(&p["delta"])?;
            }
            "thread/status/changed"
            | "thread/tokenUsage/updated"
            | "thread/name/updated"
            | "mcpServer/startupStatus/updated" => {}
            "item/started"
            | "item/completed"
            | "item/reasoning/textDelta"
            | "item/reasoning/summaryTextDelta"
            | "item/reasoning/summaryPartAdded"
            | "item/commandExecution/outputDelta"
            | "item/fileChange/outputDelta"
            | "turn/diff/updated"
            | "turn/plan/updated"
                if p["turnId"] == turn_id => {}
            _ => {
                #[cfg(test)]
                tracing::info!(
                    event = "conformance_provider_rpc",
                    stage = "codex_turn_notification",
                    method
                );
                return Err(E::Protocol);
            }
        }
    }
}
