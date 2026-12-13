//! A separate Worker-only exchange. Read-only Vibe keeps its existing HOME,
//! tool denials and generic ACP loop. That loop intentionally hides replay,
//! so it cannot authorize a resumed, action-capable Worker.
use crate::{
    harnesses::{
        Harnesses, worker_load,
        worker_rpc::{
            self as rpc, NativeSpec, Rpc, Spec,
            acp::{bound, listed, result, setting},
            codedb_vibe,
        },
    },
    worker_execution::{
        WorkerPort, WorkerRun,
        native_resume::{Verified, evidence},
    },
    worker_runtime_contract::Enforcement,
};
use sakti_runtime_contract::RunErrorCode as E;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

const MODE: &str = "auto-approve";
const OPTION: &str = "thinking";
const BASE: Spec = Spec {
    id: "mistral-vibe",
    version: "3.2.1",
    option: OPTION,
    enforcement: Enforcement::Native,
    credential: "MISTRAL_API_KEY",
    locate: |dir, entry, receipt| {
        let path = dir.join("requirements.txt");
        if entry != dir.join(".venv/bin/vibe-acp") || !path.symlink_metadata().ok()?.is_file() {
            return None;
        }
        let mut bytes = Vec::new();
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .ok()?
            .take(4 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        (bytes.len() <= 4 * 1024 * 1024
            && receipt["integrity"] == format!("requirements-sha256:{:x}", Sha256::digest(&bytes))
            && std::str::from_utf8(&bytes).ok()?.contains("--hash=sha256:")
            && std::str::from_utf8(&bytes)
                .ok()?
                .lines()
                .any(|line| line.split_ascii_whitespace().next() == Some("mistral-vibe==3.2.1")))
        .then(|| entry.to_owned())
    },
    // This spec is never a legacy route. No ambient token or provider
    // profile fallback when no dedicated Worker slot has been provisioned.
    configure: |_, _, _| Err(E::PolicyUnsupported),
    exchange: |_, _, _| Box::pin(async { Err(E::PolicyUnsupported) }),
};

const NATIVE: NativeSpec = NativeSpec {
    base: &BASE,
    configure: |cmd, home, key, store| {
        let mut config = toml_edit::DocumentMut::new();
        config["session_logging"] = toml_edit::Item::Table(toml_edit::Table::new());
        config["session_logging"]["save_dir"] =
            toml_edit::value(store.to_str().ok_or(E::PolicyUnsupported)?);
        config["session_logging"]["generate_titles"] = toml_edit::value(false);
        fs::write(home.join("config.toml"), config.to_string()).map_err(|_| E::Unavailable)?;
        cmd.env("VIBE_HOME", home)
            .env("MISTRAL_API_KEY", key)
            .env("VIBE_ENABLE_MCP", "false")
            .env("VIBE_ENABLE_CONNECTORS", "false")
            .env("VIBE_EXPERIMENTAL_ENABLE_REMOTE_PLUGINS", "false")
            .env("VIBE_EXPERIMENTAL_ENABLE_REGISTRY_SKILLS", "false")
            .env("VIBE_EXPERIMENTAL_TARGET_RUNTIME", "false")
            .env("VIBE_DISABLED_SKILLS", r#"["*"]"#)
            .env("VIBE_DEFAULT_AGENT", "default")
            .env("PYTHONNOUSERSITE", "1")
            .env("PYTHONSAFEPATH", "1");
        Ok(())
    },
    exchange: |wire, run, base, store| Box::pin(turn(wire, run, base, store)),
};

// Bind the exact tool ceiling and launch descriptor in addition to (not
// instead of) the existing mode, selection, install and session evidence.
// Unavailable CodeDB retains the old no-MCP identity byte for byte.
fn effective(base: [u8; 32], server: Option<&Value>) -> [u8; 32] {
    let Some(server) = server else { return base };
    let mut digest = Sha256::new();
    digest.update(b"sakti.worker.vibe.codedb.v1");
    digest.update(base);
    digest.update(json!([codedb_vibe::TOOLS, server]).to_string());
    digest.finalize().into()
}

pub(crate) fn native_verified(harnesses: &Harnesses, run: &WorkerRun) -> Option<Verified> {
    let mut proof = rpc::native_verified(harnesses, run, &BASE)?;
    let server = codedb_vibe::select(&run.data_root, &run.cwd, BASE.version);
    proof.policy = effective(proof.policy, server.as_ref());
    Some(proof)
}

pub(crate) fn native_port(harnesses: Harnesses, store: PathBuf) -> WorkerPort {
    rpc::native_port_with_mcp(harnesses, &NATIVE, store, |cmd, run, home| {
        codedb_vibe::prepare(cmd, home, &run.data_root, &run.cwd, BASE.version)
    })
}

fn update<'a>(frame: &'a Value, sid: &str) -> Result<&'a Value, E> {
    let p = &frame["params"];
    if frame["jsonrpc"] != "2.0"
        || frame["method"] != "session/update"
        || frame.get("id").is_some()
        || frame.get("error").is_some()
        || frame.get("result").is_some()
        || p["sessionId"] != sid
        || p.get("turnId").is_some()
    {
        return Err(E::Protocol);
    }
    Ok(&p["update"])
}

#[derive(Default)]
struct Replay {
    frames: usize,
    bytes: usize,
    saw_user: bool,
    saw_answer: bool,
}

impl Replay {
    // No permission handling, user-visible deltas, stored text, or tool
    // calls. A live request can never be classified as historical replay.
    fn discard(&mut self, frame: &Value, sid: &str) -> Result<(), E> {
        let u = update(frame, sid)?;
        self.frames += 1;
        self.bytes += serde_json::to_vec(frame).map_err(|_| E::Protocol)?.len();
        if self.frames > 512 || self.bytes > 1024 * 1024 {
            return Err(E::ReplyTooLarge);
        }
        match u["sessionUpdate"].as_str() {
            Some(kind @ ("user_message_chunk" | "agent_message_chunk" | "agent_thought_chunk"))
                if u["content"]["type"] == "text" && u["content"]["text"].is_string() =>
            {
                if kind == "user_message_chunk" {
                    self.saw_user = true;
                    self.saw_answer = false;
                } else if kind == "agent_message_chunk" && self.saw_user {
                    self.saw_answer = true;
                }
            }
            Some("tool_call" | "tool_call_update")
                if u["toolCallId"].as_str().is_some_and(rpc::token)
                    && matches!(u["status"].as_str(), Some("completed" | "failed")) => {}
            Some("usage_update" | "available_commands_update" | "session_info_update") => {}
            _ => return Err(E::PolicyUnsupported),
        }
        Ok(())
    }
}

async fn call(wire: &mut Rpc<'_>, id: u64, method: &str, params: Value) -> Result<Value, E> {
    let loading = method == "session/load";
    let mut replay = Replay::default();
    wire.send(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
        .await?;
    loop {
        let frame = wire.next().await?;
        if frame.get("method").is_none() {
            let reply = result(&frame, id)?;
            if loading && !replay.saw_answer {
                return Err(E::PolicyUnsupported);
            }
            return Ok(reply.clone());
        }
        let sid = params["sessionId"].as_str().ok_or(E::Protocol)?;
        if loading {
            replay.discard(&frame, sid)?;
            continue;
        }
        let u = update(&frame, sid)?;
        match u["sessionUpdate"].as_str() {
            Some("usage_update" | "available_commands_update" | "session_info_update") => {}
            Some("current_mode_update") if u["currentModeId"] == MODE => {}
            Some("current_model_update")
                if params["configId"] == "model" && u["currentModelId"] == params["value"] => {}
            Some("config_option_update")
                if setting(&u["configOptions"], "mode", Some(MODE))? == MODE => {}
            _ => return Err(E::PolicyUnsupported),
        }
    }
}

fn observed(run: &WorkerRun, options: &Value) -> Result<[u8; 32], E> {
    if setting(options, "mode", Some(MODE))? != MODE {
        return Err(E::PolicyUnsupported);
    }
    evidence::policy(
        run,
        setting(options, "model", None)?,
        Some(setting(options, OPTION, None)?),
    )
    .ok_or(E::UnsupportedConfiguration)
}

fn metadata(run: &WorkerRun, u: &Value) -> bool {
    match u["sessionUpdate"].as_str() {
        Some("usage_update" | "available_commands_update" | "session_info_update") => true,
        Some("config_option_update") => observed(run, &u["configOptions"]).is_ok(),
        Some("current_mode_update") => u["currentModeId"] == MODE,
        Some("current_model_update") => {
            u["currentModelId"].as_str() == run.selection.configuration.model.as_deref()
        }
        _ => false,
    }
}

async fn turn(wire: &mut Rpc<'_>, run: &WorkerRun, base: String, store: &Path) -> Result<(), E> {
    let requested = wire.native_open(run, store).await?;
    let init = call(
        wire,
        1,
        "initialize",
        json!({"protocolVersion":1,"clientCapabilities":{},
            "clientInfo":{"name":"sakti-host","version":env!("CARGO_PKG_VERSION")}}),
    )
    .await?;
    if init["protocolVersion"] != 1
        || init["agentInfo"]["version"] != BASE.version
        || init["agentInfo"]["name"] != "@mistralai/mistral-vibe"
        || init["agentCapabilities"]["loadSession"] != true
        || !init["agentCapabilities"]["sessionCapabilities"]["list"].is_object()
    {
        return Err(E::PolicyUnsupported);
    }
    let status = call(wire, 2, "_auth/status", json!({})).await?;
    if status["authenticated"] != true
        || !status["configError"].is_null()
        || !status["customDomain"].is_null()
    {
        return Err(E::AuthRequired);
    }
    let expected = if evidence::empty(run, store) {
        None
    } else {
        requested.clone()
    };
    let inventory = call(wire, 3, "session/list", json!({"cwd":run.cwd})).await?;
    if !listed(&inventory, &run.cwd, expected.as_deref()) {
        return Err(E::PolicyUnsupported);
    }
    let restore = wire.resolve(run, store, requested).await?;
    if expected != restore {
        return Err(E::PolicyUnsupported);
    }
    let server = wire.mcp_server.take();
    let servers = Value::Array(server.iter().cloned().collect());
    let opened = if let Some(id) = restore.as_deref() {
        let mut frame = worker_load(&init, &run.cwd, id).ok_or(E::PolicyUnsupported)?;
        frame["params"]["mcpServers"] = servers;
        call(wire, 4, "session/load", frame["params"].take()).await?
    } else {
        call(
            wire,
            4,
            "session/new",
            json!({"cwd":run.cwd,"mcpServers":servers}),
        )
        .await?
    };
    let sid = bound(&opened, &run.cwd, restore.as_deref())?;
    let mut options = opened["configOptions"].clone();
    let config = &run.selection.configuration;
    let model = config.model.as_deref().ok_or(E::UnsupportedConfiguration)?;
    let level = config
        .options
        .get(OPTION)
        .ok_or(E::UnsupportedConfiguration)?;
    for (id, key, value) in [
        (5, "mode", MODE),
        (6, "model", model),
        (7, OPTION, level.as_str()),
    ] {
        if setting(&options, key, Some(value))? != value || key == "mode" {
            let changed = call(
                wire,
                id,
                "session/set_config_option",
                json!({"sessionId":sid,"configId":key,"value":value}),
            )
            .await?;
            options = changed["configOptions"].clone();
            if setting(&options, key, None)? != value || setting(&options, "mode", None)? != MODE {
                return Err(E::PolicyUnsupported);
            }
        }
    }
    let policy = effective(observed(run, &options)?, server.as_ref());
    let mut prompt = wire.prompt(run, store, sid, Some(policy), base).await?;
    if server.is_some() {
        prompt = codedb_vibe::guided(&prompt);
    }
    wire.dispatch(
        &json!({"jsonrpc":"2.0","id":8,"method":"session/prompt",
            "params":{"sessionId":sid,"prompt":[{"type":"text","text":prompt}]}}),
        |frame| update(frame, sid).is_ok_and(|u| metadata(run, u)),
    )
    .await?;
    #[cfg(test)]
    crate::worker_execution::conformance::sent();
    wire.cancel =
        Some(json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":sid}}));
    loop {
        let frame = wire.next().await?;
        if frame.get("method").is_none() {
            return if result(&frame, 8)?["stopReason"] == "end_turn" {
                Ok(())
            } else {
                Err(E::Protocol)
            };
        }
        let u = update(&frame, sid)?;
        if metadata(run, u) {
            continue;
        }
        match u["sessionUpdate"].as_str() {
            Some("agent_message_chunk") if u["content"]["type"] == "text" => {
                wire.visible(&u["content"]["text"])?;
            }
            Some("agent_thought_chunk" | "plan" | "tool_call" | "tool_call_update") => {}
            _ => return Err(E::Protocol),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_is_bounded_scoped_and_never_authorizes_work() {
        let id = uuid::Uuid::new_v4().to_string();
        let mut frame = json!({"jsonrpc":"2.0","method":"session/update",
            "params":{"sessionId":id,"update":{"sessionUpdate":"user_message_chunk",
            "content":{"type":"text","text":"private history"}}}});
        let mut replay = Replay::default();
        assert!(replay.discard(&frame, "foreign").is_err());
        frame["id"] = json!(1);
        assert!(replay.discard(&frame, &id).is_err());
        frame.as_object_mut().unwrap().remove("id");
        replay.discard(&frame, &id).unwrap();
        assert!(!replay.saw_answer);
        frame["params"]["update"]["sessionUpdate"] = json!("agent_message_chunk");
        replay.discard(&frame, &id).unwrap();
        assert!(replay.saw_answer);
        frame["params"]["update"] = json!({"sessionUpdate":"tool_call","status":"pending"});
        assert!(replay.discard(&frame, &id).is_err());
        frame["params"]["update"] = json!({"sessionUpdate":"usage_update"});
        let mut replay = Replay::default();
        for _ in 0..512 {
            replay.discard(&frame, &id).unwrap();
        }
        assert_eq!(replay.discard(&frame, &id), Err(E::ReplyTooLarge));
        frame["params"]["update"]["padding"] = json!("x".repeat(1024 * 1024));
        assert_eq!(
            Replay::default().discard(&frame, &id),
            Err(E::ReplyTooLarge)
        );
    }
}
