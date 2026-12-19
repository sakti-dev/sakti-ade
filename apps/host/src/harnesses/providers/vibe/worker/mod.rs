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
        let mut config = if key.is_empty() {
            rpc::vibe_keyring_profile(home)?
        } else {
            cmd.env("MISTRAL_API_KEY", key);
            toml_edit::DocumentMut::new()
        };
        config["session_logging"] = toml_edit::Item::Table(toml_edit::Table::new());
        config["session_logging"]["save_dir"] =
            toml_edit::value(store.to_str().ok_or(E::PolicyUnsupported)?);
        config["session_logging"]["generate_titles"] = toml_edit::value(false);
        fs::write(home.join("config.toml"), config.to_string()).map_err(|_| E::Unavailable)?;
        cmd.env("VIBE_HOME", home)
            // Work Slice delegation belongs to the Host. Vibe's task tool
            // creates child sessions outside this Worker's native binding.
            .env("VIBE_DISABLED_TOOLS", r#"["task"]"#)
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
    exchange: |wire, run, base, store| Box::pin(turn(wire, run, base, store, false)),
};

const KEYRING: NativeSpec = NativeSpec {
    exchange: |wire, run, base, store| Box::pin(turn(wire, run, base, store, true)),
    ..NATIVE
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

pub(crate) fn keyring_verified(harnesses: &Harnesses, run: &WorkerRun) -> Option<Verified> {
    rpc::vibe_keyring_verified(harnesses, run, &BASE)
}

pub(crate) fn keyring_port(harnesses: Harnesses, store: PathBuf) -> WorkerPort {
    rpc::vibe_keyring_port(harnesses, &KEYRING, store)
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

fn historical_notice(u: &Value) -> bool {
    match u["sessionUpdate"].as_str() {
        Some("tool_call" | "tool_call_update") => {
            u["toolCallId"].as_str().is_some_and(rpc::token)
                && (matches!(u["status"].as_str(), Some("completed" | "failed"))
                    || (u["kind"] == "think"
                        && u["_meta"]["checkpoint_kind"]
                            .as_str()
                            .is_some_and(rpc::token)))
        }
        Some("plan") => u["entries"].is_array(),
        _ => false,
    }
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
            Some("usage_update" | "available_commands_update" | "session_info_update") => {}
            _ if historical_notice(u) => {}
            _ => return Err(E::PolicyUnsupported),
        }
        Ok(())
    }
}

async fn call(
    wire: &mut Rpc<'_>,
    run: &WorkerRun,
    id: u64,
    method: &str,
    params: Value,
) -> Result<Value, E> {
    let loading = method == "session/load";
    let mut replay = Replay::default();
    let mut opening = None;
    wire.send(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
        .await?;
    loop {
        let frame = wire.next().await?;
        if frame.get("method").is_none() {
            let reply = result(&frame, id)?;
            if loading && !replay.saw_answer {
                return Err(E::PolicyUnsupported);
            }
            if opening
                .as_deref()
                .is_some_and(|id| reply["sessionId"] != id)
            {
                return Err(E::Protocol);
            }
            #[cfg(test)]
            tracing::info!(event = "conformance_provider_rpc", stage = method);
            return Ok(reply.clone());
        }
        let sid = if method == "session/new" {
            let value = frame["params"]["sessionId"]
                .as_str()
                .filter(|id| rpc::token(id))
                .ok_or(E::Protocol)?;
            opening.get_or_insert_with(|| value.to_owned()).as_str()
        } else {
            params["sessionId"].as_str().ok_or(E::Protocol)?
        };
        if loading {
            replay.discard(&frame, sid)?;
            continue;
        }
        let u = update(&frame, sid).inspect_err(|_| {
            #[cfg(test)]
            tracing::info!(
                event = "conformance_provider_rpc",
                stage = "invalid_update_envelope",
                method = frame["method"].as_str().unwrap_or("unknown"),
                update = frame["params"]["update"]["sessionUpdate"]
                    .as_str()
                    .unwrap_or("unknown"),
                known_session = frame["params"]["sessionId"] == sid,
                has_turn_id = frame["params"].get("turnId").is_some()
            );
        })?;
        if method == "_identity/read" && metadata(run, u) {
            continue;
        }
        if run.follow_up.is_some() && historical_notice(u) {
            continue;
        }
        match u["sessionUpdate"].as_str() {
            Some("usage_update" | "available_commands_update" | "session_info_update") => {}
            Some("current_mode_update") if u["currentModeId"] == MODE => {}
            Some("current_model_update")
                if params["configId"] == "model" && u["currentModelId"] == params["value"] => {}
            Some("config_option_update")
                if setting(&u["configOptions"], "mode", Some(MODE))? == MODE => {}
            _ => {
                #[cfg(test)]
                tracing::info!(
                    event = "conformance_provider_rpc",
                    stage = "unexpected_setup_notification",
                    method,
                    update = u["sessionUpdate"].as_str().unwrap_or("unknown")
                );
                return Err(E::PolicyUnsupported);
            }
        }
    }
}

fn retry_notice(frame: &Value, sid: &str) -> bool {
    let params = &frame["params"];
    frame["jsonrpc"] == "2.0"
        && frame["method"] == "_session/retrying"
        && frame.get("id").is_none()
        && frame.get("error").is_none()
        && frame.get("result").is_none()
        && params["sessionId"] == sid
        && params["category"].as_str().is_some_and(rpc::token)
        && params["detail"].is_string()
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

async fn turn(
    wire: &mut Rpc<'_>,
    run: &WorkerRun,
    base: String,
    store: &Path,
    keyring: bool,
) -> Result<(), E> {
    let requested = wire.native_open(run, store).await?;
    let init = call(
        wire,
        run,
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
    let status = call(wire, run, 2, "_auth/status", json!({})).await?;
    if status["authenticated"] != true
        || !status["configError"].is_null()
        || !status["customDomain"].is_null()
        || (keyring && status["authState"] != "os_keyring")
    {
        return Err(E::AuthRequired);
    }
    let expected = if !keyring && evidence::empty(run, store) {
        None
    } else {
        requested.clone()
    };
    let inventory = call(wire, run, 3, "session/list", json!({"cwd":run.cwd})).await?;
    if !listed(&inventory, &run.cwd, expected.as_deref()) {
        return Err(E::PolicyUnsupported);
    }
    let restore = if keyring {
        if requested
            .as_deref()
            .is_some_and(|id| !rpc::vibe_keyring_session(run, store, id))
        {
            return Err(E::PolicyUnsupported);
        }
        requested
    } else {
        wire.resolve(run, store, requested).await?
    };
    if expected != restore {
        return Err(E::PolicyUnsupported);
    }
    let server = wire.mcp_server.take();
    let servers = Value::Array(server.iter().cloned().collect());
    let opened = if let Some(id) = restore.as_deref() {
        let mut frame = worker_load(&init, &run.cwd, id).ok_or(E::PolicyUnsupported)?;
        frame["params"]["mcpServers"] = servers;
        call(wire, run, 4, "session/load", frame["params"].take()).await?
    } else {
        call(
            wire,
            run,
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
    let custom_model =
        crate::agents::model_preferences::is_custom_at(&run.data_root, "mistral-vibe", model);
    let level = config
        .options
        .get(OPTION)
        .ok_or(E::UnsupportedConfiguration)?;
    for (id, key, value) in [
        (5, "mode", MODE),
        (6, "model", model),
        (7, OPTION, level.as_str()),
    ] {
        let expected = if key == "model" && custom_model {
            None
        } else {
            Some(value)
        };
        if setting(&options, key, expected)? != value || key == "mode" {
            let changed = call(
                wire,
                run,
                id,
                "session/set_config_option",
                json!({"sessionId":sid,"configId":key,"value":value}),
            )
            .await?;
            options = changed["configOptions"].clone();
            if setting(&options, key, None)? != value || setting(&options, "mode", None)? != MODE {
                #[cfg(test)]
                tracing::info!(
                    event = "conformance_provider_rpc",
                    stage = "effective_option_mismatch",
                    key,
                    mode = setting(&options, "mode", None).ok(),
                    current = setting(&options, key, None).ok()
                );
                return Err(E::PolicyUnsupported);
            }
        }
    }
    if keyring {
        let identity = call(wire, run, 9, "_identity/read", json!({"sessionId":sid})).await?;
        let principal = rpc::vibe_principal(run, &identity, &status["customDomain"])?;
        wire.confirm_principal(run, principal).await?;
    }
    let policy = effective(observed(run, &options)?, server.as_ref());
    let mut prompt = wire.prompt(run, store, sid, Some(policy), base).await?;
    #[cfg(test)]
    tracing::info!(
        event = "conformance_provider_rpc",
        stage = "host_prompt_grant"
    );
    if server.is_some() {
        prompt = codedb_vibe::guided(&prompt);
    }
    run.record_context(&prompt, setting(&options, "model", None).ok())
        .await;
    wire.dispatch(
        &json!({"jsonrpc":"2.0","id":8,"method":"session/prompt",
            "params":{"sessionId":sid,"prompt":[{"type":"text","text":prompt}]}}),
        |frame| {
            update(frame, sid)
                .is_ok_and(|u| metadata(run, u) || (restore.is_some() && historical_notice(u)))
        },
    )
    .await?;
    #[cfg(test)]
    tracing::info!(event = "conformance_provider_rpc", stage = "prompt_written");
    #[cfg(test)]
    crate::worker_execution::conformance::sent();
    wire.cancel =
        Some(json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":sid}}));
    use crate::db::conversation_context;
    let mut last_usage = None;
    loop {
        let frame = wire.next().await?;
        if frame.get("method").is_none() {
            if let Some(usage) = last_usage {
                conversation_context::usage(&run.data_root, &run.operation_id, usage).await;
            }
            #[cfg(test)]
            tracing::info!(
                event = "conformance_provider_rpc",
                stage = "prompt_terminal"
            );
            if result(&frame, 8)?["stopReason"] != "end_turn" {
                return Err(E::Protocol);
            }
            // Closing stdin lets Vibe's ACP server own shutdown after the
            // terminal response. The Host verifies the checkpoint after reap.
            return Ok(());
        }
        if retry_notice(&frame, sid) {
            continue;
        }
        let u = update(&frame, sid).inspect_err(|_| {
            #[cfg(test)]
            tracing::info!(
                event = "conformance_provider_rpc",
                stage = "invalid_turn_envelope",
                method = frame["method"].as_str().unwrap_or("unknown"),
                update = frame["params"]["update"]["sessionUpdate"]
                    .as_str()
                    .unwrap_or("unknown"),
                known_session = frame["params"]["sessionId"] == sid,
                has_turn_id = frame["params"].get("turnId").is_some()
            );
        })?;
        if u["sessionUpdate"] == "usage_update"
            && let Some(usage) = conversation_context::acp_usage(u)
        {
            last_usage = Some(usage);
        }
        if metadata(run, u) {
            continue;
        }
        match u["sessionUpdate"].as_str() {
            Some("agent_message_chunk") if u["content"]["type"] == "text" => {
                wire.visible(&u["content"]["text"])?;
            }
            Some("agent_thought_chunk" | "plan" | "tool_call" | "tool_call_update") => {}
            _ => {
                #[cfg(test)]
                tracing::info!(
                    event = "conformance_provider_rpc",
                    stage = "unexpected_turn_notification",
                    update = u["sessionUpdate"].as_str().unwrap_or("unknown")
                );
                return Err(E::Protocol);
            }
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

    #[test]
    fn retry_notice_is_scoped_and_never_accepts_a_request() {
        let mut frame = json!({"jsonrpc":"2.0","method":"_session/retrying",
            "params":{"sessionId":"session","category":"provider","detail":"temporary error"}});
        assert!(retry_notice(&frame, "session"));
        assert!(!retry_notice(&frame, "other"));
        frame["id"] = json!(42);
        assert!(!retry_notice(&frame, "session"));
    }
}
