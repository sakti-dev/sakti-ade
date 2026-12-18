use super::{OPTION, VERSION};
use crate::{
    harnesses::worker_rpc::{
        Rpc,
        acp::{bound, field, listed, result, setting},
        token,
    },
    worker_execution::{
        WorkerRun,
        native_resume::{antigravity as resume, evidence},
    },
};
use sakti_runtime_contract::RunErrorCode as E;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path};

fn policy(options: &Value) -> Result<(), E> {
    if setting(options, "mode", Some("default"))? != "default" {
        return Err(E::PolicyUnsupported);
    }
    Ok(())
}

// Only during the pre-prompt ACP negotiation. A successful Google /models
// authentication check is not evidence that this adapter offers a selection.
// Keep provider data, account IDs and untrusted option values out of logs.
fn unavailable(key: &str) -> E {
    if key == "model" {
        tracing::info!(event = "antigravity_model_unavailable");
    } else {
        tracing::info!(event = "antigravity_thought_level_unavailable");
    }
    E::UnsupportedConfiguration
}

async fn call(wire: &mut Rpc<'_>, id: u64, method: &str, params: Value) -> Result<Value, E> {
    wire.send(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
        .await?;
    loop {
        let frame = wire.next().await?;
        if frame.get("method").is_none() {
            return result(&frame, id).cloned();
        }
        // No incoming permission request (or other action) during negotiation.
        if frame.get("id").is_some()
            || frame.get("result").is_some()
            || frame.get("error").is_some()
            || frame["params"].get("turnId").is_some()
            || frame["jsonrpc"] != "2.0"
            || frame["method"] != "session/update"
            || !params["sessionId"].is_string()
            || frame["params"]["sessionId"] != params["sessionId"]
        {
            return Err(E::Protocol);
        }
        let update = &frame["params"]["update"];
        match update["sessionUpdate"].as_str() {
            Some("available_commands_update" | "session_info_update") => {}
            Some("config_option_update") => policy(&update["configOptions"])?,
            Some("current_mode_update") if update["currentModeId"] == "default" => {}
            Some("current_model_update")
                if params["configId"] == "model" && update["currentModelId"] == params["value"] => {
            }
            _ => return Err(E::PolicyUnsupported),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Permission {
    session_id: String,
    tool_call: Action,
    options: Vec<Choice>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Action {
    tool_call_id: String,
    title: String,
    kind: String,
    status: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Choice {
    option_id: String,
    name: String,
    kind: String,
}

// This is an allowlist, not a title classifier. Unknown metadata (including
// warnings), interactions, terminal delegation, MCP, and untyped inputs fail shut.
fn one_shot(
    frame: &Value,
    sid: &str,
    requests: &mut BTreeSet<String>,
    tools: &mut BTreeSet<String>,
) -> Option<String> {
    if frame.as_object()?.len() != 4
        || frame["method"] != "session/request_permission"
        || requests.len() >= 256
        || !requests.insert(frame["id"].to_string())
    {
        return None;
    }
    let req: Permission = serde_json::from_value(frame["params"].clone()).ok()?;
    let action = req.tool_call;
    if req.session_id != sid
        || !token(&action.tool_call_id)
        || !action
            .tool_call_id
            .strip_prefix("call-")
            .or_else(|| action.tool_call_id.strip_prefix("call_"))
            .is_some_and(|suffix| {
                !suffix.is_empty()
                    && suffix
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            })
        || action.status != "pending"
        || !token(&action.title)
        || !matches!(
            action.kind.as_str(),
            "read" | "edit" | "execute" | "move" | "delete"
        )
        || !tools.insert(action.tool_call_id)
        || req.options.len() > 4
    {
        return None;
    }
    let mut seen = BTreeSet::new();
    let mut selected = None;
    for choice in req.options {
        if !token(&choice.name)
            || !token(&choice.option_id)
            || !seen.insert(choice.option_id.clone())
        {
            return None;
        }
        match choice.kind.as_str() {
            "allow_once" if selected.is_none() => selected = Some(choice.option_id),
            "reject_once" | "reject_always" | "allow_always" => {}
            _ => return None,
        }
    }
    selected
}

pub(super) async fn turn(
    wire: &mut Rpc<'_>,
    run: &WorkerRun,
    mut prompt: String,
    store: Option<&Path>,
) -> Result<(), E> {
    let mut restore = match store {
        Some(dir) => wire.native_open(run, dir).await?,
        None => None,
    };
    let init = call(
        wire,
        1,
        "initialize",
        json!({
            "protocolVersion":1,"clientCapabilities":{},
            "clientInfo":{"name":"sakti-host","version":env!("CARGO_PKG_VERSION")}
        }),
    )
    .await?;
    if init["protocolVersion"] != 1
        || init["agentInfo"]["name"] != "Antigravity ACP Server"
        || init["agentInfo"]["version"] != VERSION
        || !init["agentCapabilities"].is_object()
    {
        return Err(E::PolicyUnsupported);
    }
    if let Some(dir) = store {
        let caps = &init["agentCapabilities"]["sessionCapabilities"];
        if !caps["resume"].is_object() || !caps["list"].is_object() {
            return Err(E::PolicyUnsupported);
        }
        let inventory = call(wire, 10, "session/list", json!({"cwd":run.cwd})).await?;
        let expected = if evidence::empty(run, dir) {
            None
        } else {
            restore.clone()
        };
        if !listed(&inventory, &run.cwd, expected.as_deref()) {
            return Err(E::PolicyUnsupported);
        }
        restore = wire.resolve(run, dir, restore).await?;
        if restore != expected {
            return Err(E::PolicyUnsupported);
        }
    }
    let new = if let Some(id) = restore.as_deref() {
        let mut frame = resume::restore(run, &init, id).ok_or(E::PolicyUnsupported)?;
        call(wire, 2, "session/resume", frame["params"].take()).await?
    } else {
        call(
            wire,
            2,
            "session/new",
            json!({"cwd":run.cwd,"mcpServers":[]}),
        )
        .await?
    };
    let sid = if store.is_some() {
        bound(&new, &run.cwd, restore.as_deref())?
    } else {
        field(&new["sessionId"])?
    };
    if new.get("cwd").is_some_and(|p| p != &json!(run.cwd))
        || new
            .get("modes")
            .is_some_and(|m| m["currentModeId"] != "default")
    {
        return Err(E::PolicyUnsupported);
    }
    let mut options = new["configOptions"].clone();
    policy(&options)?;
    let c = &run.selection.configuration;
    let current = setting(&options, "model", None).map_err(|_| unavailable("model"))?;
    let model = c.model.as_deref().unwrap_or(current).to_owned();
    let effort = c.options.get(OPTION).map(String::as_str);
    for (number, key, value) in [(3, "model", Some(model.as_str())), (4, OPTION, effort)] {
        let Some(value) = value else { continue };
        if setting(&options, key, Some(value)).map_err(|_| unavailable(key))? != value {
            let changed = call(
                wire,
                number,
                "session/set_config_option",
                json!({"sessionId":sid,"configId":key,"value":value}),
            )
            .await?;
            options = changed["configOptions"].clone();
            policy(&options)?;
            if setting(&options, key, Some(value)).map_err(|_| unavailable(key))? != value {
                return Err(unavailable(key));
            }
        }
    }
    let verified = |opts: &Value| -> Result<(), E> {
        policy(opts)?;
        if setting(opts, "model", None)? != model
            || (effort.is_some() && Some(setting(opts, OPTION, None)?) != effort)
        {
            return Err(E::UnsupportedConfiguration);
        }
        Ok(())
    };
    verified(&options)?;
    if let Some(dir) = store {
        // Resume need not echo a session ID. A single exact worktree listing,
        // then the scoped options response, anchor that request. No startup
        // permission request or user/tool work is served by call().
        let inventory = call(wire, 11, "session/list", json!({"cwd":run.cwd})).await?;
        let link = wire.home.join(".gemini/antigravity-cli/conversations");
        if !listed(&inventory, &run.cwd, Some(sid))
            || !std::fs::read_link(link).is_ok_and(|p| p.as_os_str() == dir.as_os_str())
        {
            return Err(E::PolicyUnsupported);
        }
        let observed = evidence::policy(
            run,
            setting(&options, "model", None)?,
            Some(setting(&options, OPTION, None)?),
        );
        prompt = wire.prompt(run, dir, sid, observed, prompt).await?;
    }
    // One fresh process and one outstanding prompt. Never reuse permission IDs.
    let mut requests = BTreeSet::new();
    let mut tools = BTreeSet::new();
    run.record_context(&prompt, setting(&options, "model", None).ok())
        .await;
    wire.dispatch(
        &json!({"jsonrpc":"2.0","id":5,"method":"session/prompt",
        "params":{"sessionId":sid,"prompt":[{"type":"text","text":prompt}]}}),
        |frame| {
            let update = &frame["params"]["update"];
            frame["jsonrpc"] == "2.0"
                && frame.get("error").is_none()
                && frame.get("result").is_none()
                && frame["params"].get("turnId").is_none()
                && frame["method"] == "session/update"
                && frame["params"]["sessionId"] == sid
                && match update["sessionUpdate"].as_str() {
                    Some("available_commands_update" | "session_info_update") => true,
                    Some("config_option_update") => verified(&update["configOptions"]).is_ok(),
                    Some("current_mode_update") => update["currentModeId"] == "default",
                    Some("current_model_update") => update["currentModelId"] == model,
                    _ => false,
                }
        },
    )
    .await?;
    #[cfg(test)]
    crate::worker_execution::conformance::sent();
    wire.cancel =
        Some(json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":sid}}));
    use crate::db::conversation_context;
    let mut last_usage = None;
    loop {
        let frame = wire.next().await?;
        if frame["jsonrpc"] != "2.0" {
            return Err(E::Protocol);
        }
        if frame.get("method").is_none() {
            if let Some(usage) = last_usage {
                conversation_context::usage(&run.data_root, &run.operation_id, usage).await;
            }
            return if result(&frame, 5)?["stopReason"] == "end_turn" {
                Ok(())
            } else {
                Err(E::Protocol)
            };
        }
        if frame.get("result").is_some() || frame.get("error").is_some() {
            return Err(E::Protocol);
        }
        let p = &frame["params"];
        if let Some(id) = frame.get("id") {
            if frame["method"] != "session/request_permission"
                || !(id.is_i64() || id.as_str().is_some_and(token))
            {
                return Err(E::Protocol);
            }
            let choice = one_shot(&frame, sid, &mut requests, &mut tools);
            let outcome = match &choice {
                Some(option) => json!({"outcome":"selected","optionId":option}),
                None => json!({"outcome":"cancelled"}),
            };
            wire.active()?;
            wire.send(&json!({"jsonrpc":"2.0","id":id,"result":{"outcome":outcome}}))
                .await?;
            if choice.is_none() {
                return Err(E::Protocol);
            }
            continue;
        }
        if frame["method"] != "session/update" || p["sessionId"] != sid || p.get("turnId").is_some()
        {
            return Err(E::Protocol);
        }
        let update = &p["update"];
        match update["sessionUpdate"].as_str() {
            Some("agent_message_chunk") if update["content"]["type"] == "text" => {
                wire.visible(&update["content"]["text"])?;
            }
            Some("usage_update") => {
                if let Some(usage) = conversation_context::acp_usage(update) {
                    last_usage = Some(usage);
                }
            }
            Some("config_option_update") => verified(&update["configOptions"])?,
            Some("current_model_update") if update["currentModelId"] == model => {}
            Some("current_mode_update") if update["currentModeId"] == "default" => {}
            Some("tool_call" | "tool_call_update") => {
                let key = field(&update["toolCallId"])?;
                if matches!(
                    update["status"].as_str(),
                    Some("in_progress" | "completed" | "failed")
                ) {
                    tools.insert(key.into());
                }
            }
            Some(
                "agent_thought_chunk"
                | "available_commands_update"
                | "plan"
                | "session_info_update",
            ) => {}
            _ => return Err(E::Protocol),
        }
    }
}
