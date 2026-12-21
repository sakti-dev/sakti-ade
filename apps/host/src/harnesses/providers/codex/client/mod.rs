//! Host-private stock Codex app-server protocol. One connection per role
//! attempt. Role adapters own launch, credential provenance and publication;
//! this layer owns NDJSON, request disposition, correlation and turn policy.
#[cfg(test)]
mod tests;
mod transport;
pub(crate) mod turn;

use sakti_runtime_contract::RunErrorCode as E;
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path, time::Duration};
use tokio::time::timeout;
use transport::Frame;
pub(crate) use transport::Wire;

pub(crate) fn verify_sakti_codemode_inventory(response: &Value) -> Result<(), E> {
    let valid = response["nextCursor"].is_null() && response["data"].as_array().is_some_and(|rows|
        matches!(rows.as_slice(), [row] if row["name"] == "sakti" && row["toolsError"].is_null()
            && row["tools"].as_object().is_some_and(|tools| tools.len() == 1 &&
                tools.get("sakti_codemode").is_some_and(|v| v.is_object() && v.get("name").is_none_or(|n| n == "sakti_codemode")))));
    valid.then_some(()).ok_or(E::PolicyUnsupported)
}

pub(crate) fn admit_codemode_item(item: &Value, allow_web_search: bool) -> bool {
    match item["type"].as_str() {
        Some("mcpToolCall") => item["server"] == "sakti" && item["tool"] == "sakti_codemode",
        Some("webSearch") => allow_web_search,
        _ => turn::allowed_item_type(item),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Policy {
    Unrestricted,
    Restricted,
    Codemode { allow_web_search: bool },
}

impl Policy {
    pub(super) fn is_strict(self) -> bool {
        !matches!(self, Self::Unrestricted)
    }

    pub(super) fn is_codemode(self) -> bool {
        matches!(self, Self::Codemode { .. })
    }
}

pub(crate) enum Owner {
    Login { user: String, workspace: String },
}

impl Owner {
    pub(crate) fn matches(&self, reply: &Value) -> bool {
        if reply["requiresOpenaiAuth"] != true {
            return false;
        }
        match self {
            Self::Login { user, workspace } => {
                reply["account"]["type"] == "chatgpt"
                    && reply["userId"].as_str() == Some(user.as_str())
                    && (reply["workspaceRouting"].is_null()
                        || reply["workspaceRouting"]["chatgptAccountId"].as_str()
                            == Some(workspace.as_str()))
            }
        }
    }

    fn update(&self, p: &Value, verified: bool) -> Result<(), E> {
        let Self::Login { user, workspace } = self;
        if p.get("userId")
            .is_some_and(|v| v.as_str() != Some(user.as_str()))
            || p.get("workspaceRouting").is_some_and(|v| {
                !v.is_null() && v["chatgptAccountId"].as_str() != Some(workspace.as_str())
            })
            || p.get("chatgptAccountId")
                .is_some_and(|v| v.as_str() != Some(workspace.as_str()))
            || p["authMode"] != "chatgpt"
            || verified && p["reason"] != "workspaceRoutingReady"
        {
            return Err(E::AuthRequired);
        }
        // Initial account/read or the previous verified owner supplies the
        // principal, never the routing notice's auth type or plan name.
        Ok(())
    }
}

pub(crate) struct Client {
    pub(super) trace: Option<crate::db::conversation_context::raw::AdapterTrace>,
    trace_turn: Option<String>,
    serial: u64,
    pending: Option<u64>,
    owner: Owner,
    authenticated: bool,
    policy: Policy,
    pub(crate) thread: Option<String>,
    models: Vec<Value>,
    pub(crate) usage: Option<Value>,
    pub(super) continuity: bool,
    pub(super) compaction_id: Option<String>,
    pub(super) completed_turn: Option<String>,
}

fn token(id: &Value) -> Result<&str, E> {
    id.as_str()
        .filter(|s| {
            !s.is_empty() && s.len() <= 256 && s.trim() == *s && !s.chars().any(char::is_control)
        })
        .ok_or(E::Protocol)
}

impl Client {
    pub(crate) fn new(owner: Owner, restricted: bool) -> Self {
        Self::with_policy(
            owner,
            if restricted {
                Policy::Restricted
            } else {
                Policy::Unrestricted
            },
        )
    }

    pub(crate) fn new_codemode(owner: Owner, allow_web_search: bool) -> Self {
        Self::with_policy(owner, Policy::Codemode { allow_web_search })
    }

    fn with_policy(owner: Owner, policy: Policy) -> Self {
        Self {
            owner,
            policy,
            trace: None,
            trace_turn: None,
            serial: 0,
            pending: None,
            authenticated: false,
            thread: None,
            models: Vec::new(),
            usage: None,
            continuity: false,
            compaction_id: None,
            completed_turn: None,
        }
    }

    pub(crate) fn models(&self) -> &[Value] {
        &self.models
    }

    fn idle(&self, n: &Value) -> Result<(), E> {
        let p = &n["params"];
        match token(&n["method"])? {
            "account/updated" => self.owner.update(p, self.authenticated),
            "account/login/completed" | "account/logout/completed" => Err(E::AuthRequired),
            "thread/started" => {
                let tid = token(&p["thread"]["id"])?;
                if self.thread.as_deref() != Some(tid)
                    || p["thread"]
                        .get("status")
                        .is_some_and(|v| v["type"] != "idle")
                {
                    return Err(E::Protocol);
                }
                Ok(())
            }
            "thread/archived" | "thread/closed" | "thread/unarchived" | "thread/rolledBack" => {
                Err(E::PolicyUnsupported)
            }
            "thread/status/changed"
            | "thread/tokenUsage/updated"
            | "thread/name/updated"
            | "thread/goal/cleared" => {
                if self.thread.as_deref() != Some(token(&p["threadId"])?) {
                    return Err(E::Protocol);
                }
                Ok(())
            }
            "mcpServer/startupStatus/updated"
                if matches!(self.policy, Policy::Restricted)
                    || (self.policy.is_codemode() && p["name"] != "sakti") =>
            {
                Err(E::PolicyUnsupported)
            }
            "configWarning" if self.policy.is_strict() => {
                // Codex 0.176.0's static Linux binary emits an informational
                // configWarning when falling back to its bundled bubblewrap on
                // hosts without `bwrap` on PATH. Reject every other warning
                // (unrecognized keys, invalid config, execpolicy, project config).
                let summary = p["summary"].as_str().unwrap_or("");
                let bwrap_fallback = p.get("details").is_none_or(Value::is_null)
                    && p.get("path").is_none_or(Value::is_null)
                    && summary.contains("could not find bubblewrap on PATH")
                    && summary.contains("bundled bubblewrap");
                if bwrap_fallback {
                    Ok(())
                } else {
                    Err(E::PolicyUnsupported)
                }
            }
            "error" => {
                if !p["error"].is_object() || !p["error"]["message"].is_string() {
                    return Err(E::Protocol);
                }
                Err(turn::failure(&p["error"]))
            }
            "turn/started"
            | "turn/completed"
            | "item/started"
            | "item/completed"
            | "item/agentMessage/delta" => Err(E::Protocol),
            m if match self.policy {
                Policy::Unrestricted => false,
                Policy::Restricted => [
                    "item/commandExecution/",
                    "item/fileChange/",
                    "item/mcpToolCall/",
                    "item/webSearch/",
                    "item/dynamicToolCall/",
                    "item/hook/",
                ]
                .iter()
                .any(|prefix| m.starts_with(*prefix)),
                Policy::Codemode { allow_web_search } => {
                    [
                        "item/commandExecution/",
                        "item/fileChange/",
                        "item/dynamicToolCall/",
                        "item/hook/",
                    ]
                    .iter()
                    .any(|prefix| m.starts_with(*prefix))
                        || (!allow_web_search && m.starts_with("item/webSearch/"))
                }
            } =>
            {
                Err(E::PolicyUnsupported)
            }
            // Including account/rateLimits/updated, future telemetry and
            // additive metadata. They have no state transition or authority.
            _ => Ok(()),
        }
    }

    #[cfg(test)]
    pub(crate) async fn before_dispatch(&mut self, io: &mut Wire<'_>) -> Result<(), E> {
        match self.next(io).await? {
            Frame::Notice(n) => {
                if n["method"] == "thread/status/changed" && n["params"]["status"]["type"] != "idle"
                {
                    return Err(E::PolicyUnsupported);
                }
                self.idle(&n)
            }
            _ => Err(E::Protocol),
        }
    }

    async fn call(&mut self, io: &mut Wire<'_>, method: &str, params: Value) -> Result<Value, E> {
        let opening = matches!(method, "thread/start" | "thread/resume");
        let resuming = method == "thread/resume";
        let requested = if resuming {
            Some(token(&params["threadId"])?.to_owned())
        } else {
            None
        };
        if opening {
            if self.thread.is_some() {
                return Err(E::Protocol);
            }
            self.thread.clone_from(&requested);
        }
        timeout(Duration::from_secs(15), async {
            self.issue(io, method, params).await?;
            let mut announced = false;
            loop {
                match self.next(io).await? {
                    Frame::Reply(frame) => {
                        let result = self.reply(frame, requested.as_deref())?;
                        if opening {
                            let tid = token(&result["thread"]["id"])?;
                            if self.thread.as_deref().is_some_and(|id| id != tid) {
                                return Err(E::Protocol);
                            }
                            self.thread = Some(tid.to_owned());
                        }
                        return Ok(result);
                    }
                    Frame::Notice(n) if opening && n["method"] == "thread/started" => {
                        let thread = &n["params"]["thread"];
                        let tid = token(&thread["id"])?;
                        if announced
                            || self.thread.as_deref().is_some_and(|t| t != tid)
                            || thread.get("status").is_some_and(|s| s["type"] != "idle")
                        {
                            return Err(E::Protocol);
                        }
                        announced = true;
                        self.thread = Some(tid.to_owned());
                    }
                    Frame::Notice(n)
                        if opening
                            && self.thread.is_none()
                            && matches!(
                                n["method"].as_str(),
                                Some(
                                    "thread/status/changed"
                                        | "thread/tokenUsage/updated"
                                        | "thread/name/updated"
                                        | "thread/goal/cleared"
                                )
                            ) =>
                    {
                        // Stock app-server can announce advisory state before
                        // it identifies the new thread. Only its start notice
                        // or the matching RPC reply can bind the thread.
                        token(&n["params"]["threadId"])?;
                    }
                    Frame::Notice(n) => self.idle(&n)?,
                    Frame::Request(_) => return Err(E::Protocol),
                }
            }
        })
        .await
        .map_err(|_| E::Timeout)?
    }

    pub(crate) async fn initialize(&mut self, io: &mut Wire<'_>, home: &Path) -> Result<Value, E> {
        let init = self
            .call(
                io,
                "initialize",
                json!({
                    "clientInfo":{"name":"sakti-host","version":env!("CARGO_PKG_VERSION")},
                    "capabilities":{"experimentalApi":false}
                }),
            )
            .await?;
        if init["platformOs"] != "linux"
            || init["platformFamily"] != "unix"
            || init["codexHome"] != json!(home)
        {
            return Err(E::PolicyUnsupported);
        }
        token(&init["userAgent"])?;
        io.send(&json!({"method":"initialized","params":{}}))
            .await?;
        self.account(io).await?;
        let mut cursors = BTreeSet::new();
        let mut cursor = Value::Null;
        let mut bytes = 0usize;
        for _ in 0..16 {
            let page = self
                .call(
                    io,
                    "model/list",
                    json!({
                        "includeHidden":false, "limit":128, "cursor":cursor
                    }),
                )
                .await?;
            let rows = page["data"]
                .as_array()
                .filter(|rows| rows.len() <= 128)
                .ok_or(E::Protocol)?;
            bytes += serde_json::to_vec(rows).map_err(|_| E::Protocol)?.len();
            if bytes > 4 * 1024 * 1024 {
                return Err(E::UnsupportedConfiguration);
            }
            for row in rows {
                let id = token(&row["id"])?;
                if row["hidden"] == false {
                    if self.models.iter().any(|previous| previous["id"] == id) {
                        return Err(E::Protocol);
                    }
                    self.models.push(row.clone());
                }
            }
            cursor = page["nextCursor"].clone();
            if cursor.is_null() {
                return if self.models.is_empty() {
                    Err(E::UnsupportedConfiguration)
                } else {
                    Ok(init)
                };
            }
            if !cursors.insert(token(&cursor)?.to_owned()) {
                return Err(E::Protocol);
            }
        }
        Err(E::UnsupportedConfiguration)
    }

    pub(crate) async fn account(&mut self, io: &mut Wire<'_>) -> Result<(), E> {
        let reply = self
            .call(io, "account/read", json!({"refreshToken":false}))
            .await?;
        if !self.owner.matches(&reply)
            || self.continuity
                && reply["workspaceRouting"]["chatgptAccountId"]
                    .as_str()
                    .is_none()
        {
            return Err(E::AuthRequired);
        }
        self.authenticated = true;
        Ok(())
    }

    pub(crate) async fn verify_config(
        &mut self,
        io: &mut Wire<'_>,
        cwd: &Path,
        expected: &Value,
    ) -> Result<(), E> {
        let effective = self
            .call(io, "config/read", json!({"cwd":cwd,"includeLayers":true}))
            .await
            .map_err(|e| {
                if e == E::UnsupportedConfiguration {
                    E::PolicyUnsupported
                } else {
                    e
                }
            })?;
        if !role_config(&effective, expected) {
            return Err(E::PolicyUnsupported);
        }
        Ok(())
    }

    pub(crate) async fn codemode_ready(&mut self, io: &mut Wire<'_>) -> Result<(), E> {
        let thread = self.thread.clone().ok_or(E::Protocol)?;
        // Unfiltered: a second server or continuation page invalidates the proof.
        let response = self
            .call(
                io,
                "mcpServerStatus/list",
                json!({"threadId":thread,"detail":"toolsAndAuthOnly","limit":2}),
            )
            .await?;
        verify_sakti_codemode_inventory(&response)
    }

    pub(crate) async fn mcp_ready(&mut self, io: &mut Wire<'_>) -> Result<(), E> {
        let thread = self.thread.clone().ok_or(E::Protocol)?;
        let result = self
            .call(
                io,
                "mcpServerStatus/list",
                json!({
                    "threadId":thread, "serverName":"sakti", "detail":"toolsAndAuthOnly", "limit":2,
                }),
            )
            .await?;
        if result["data"].as_array().is_some_and(|rows| {
            rows.iter().any(|row| {
                row["name"] == "sakti"
                    && row["toolsError"].is_null()
                    && row["tools"]
                        .as_object()
                        .is_some_and(|tools| !tools.is_empty())
            })
        }) {
            Ok(())
        } else {
            Err(E::PolicyUnsupported)
        }
    }

    pub(crate) async fn open(
        &mut self,
        io: &mut Wire<'_>,
        params: Value,
        resume: bool,
        custom_model: bool,
    ) -> Result<Value, E> {
        if !self.authenticated || self.thread.is_some() {
            return Err(E::Protocol);
        }
        let method = if resume {
            "thread/resume"
        } else {
            "thread/start"
        };
        let opened = self.call(io, method, params.clone()).await?;
        if opened["thread"]
            .get("status")
            .is_some_and(|v| v["type"] != "idle")
            || opened["approvalPolicy"] != "never"
            || opened["approvalsReviewer"] != "user"
            || opened["modelProvider"] != "openai"
            || opened["cwd"] != params["cwd"]
            || opened["thread"]["cwd"] != params["cwd"]
            || opened["thread"]
                .get("ephemeral")
                .is_some_and(|v| *v != params["ephemeral"] && !resume)
            || opened["thread"]
                .get("modelProvider")
                .is_some_and(|m| m != "openai")
            || !resume
                && opened["thread"]
                    .get("turns")
                    .is_some_and(|v| !v.as_array().is_some_and(Vec::is_empty))
        {
            return Err(E::PolicyUnsupported);
        }
        if params["sandbox"] == "read-only" {
            if opened["thread"]["ephemeral"].as_bool()
                != Some(!resume && params["ephemeral"] == true)
                || opened["sandbox"]["type"] != "readOnly"
                || opened["sandbox"]["networkAccess"] != false
            {
                return Err(E::PolicyUnsupported);
            }
        } else if opened["sandbox"]["type"] != "dangerFullAccess" {
            return Err(E::PolicyUnsupported);
        }
        let model = token(&opened["model"])?;
        let selected = self.models.iter().find(|m| m["id"] == model);
        if (selected.is_none() && !custom_model)
            || params["model"].as_str().is_some_and(|want| model != want)
            || params["config"]["model_reasoning_effort"]
                .as_str()
                .is_some_and(|level| {
                    opened["reasoningEffort"] != level
                        || !selected
                            .and_then(|model| model["supportedReasoningEfforts"].as_array())
                            .is_some_and(|v| v.iter().any(|e| e["reasoningEffort"] == level))
                })
        {
            return Err(E::UnsupportedConfiguration);
        }
        Ok(opened)
    }

    pub(crate) async fn rollout_path(&mut self, io: &mut Wire<'_>) -> Result<(String, String), E> {
        let thread = self.thread.clone().ok_or(E::Protocol)?;
        let reply = self
            .call(io, "thread/read", json!({"threadId":thread}))
            .await?;
        if reply["thread"]["id"] != thread || reply["thread"]["status"]["type"] != "idle" {
            return Err(E::Protocol);
        }
        let path = reply["thread"]["path"]
            .as_str()
            .ok_or(E::Protocol)?
            .to_owned();
        Ok((thread, path))
    }

    // excludeTurns avoids loading tool transcripts. The Host already owns
    // a durable accepted boundary; still require complete, nonempty, idle
    // public turn headers with no duplicate IDs or unfinished predecessor.
    pub(crate) async fn history(&mut self, io: &mut Wire<'_>, tid: &str) -> Result<(), E> {
        self.history_at(io, tid, None).await
    }

    pub(super) async fn history_at(
        &mut self,
        io: &mut Wire<'_>,
        tid: &str,
        latest: Option<&str>,
    ) -> Result<(), E> {
        if self.thread.as_deref() != Some(tid) {
            return Err(E::Protocol);
        }
        let mut seen = BTreeSet::new();
        let mut cursors = BTreeSet::new();
        let mut cursor = Value::Null;
        for _ in 0..8 {
            let reply = self
                .call(
                    io,
                    "thread/turns/list",
                    json!({
                        "threadId":tid, "itemsView":"notLoaded", "sortDirection":"desc",
                        "limit":32, "cursor":cursor
                    }),
                )
                .await?;
            let rows = reply["data"]
                .as_array()
                .filter(|v| !v.is_empty() && v.len() <= 32)
                .ok_or(E::PolicyUnsupported)?;
            for item in rows {
                let id = token(&item["id"])?;
                if seen.is_empty() && latest.is_some_and(|expected| id != expected)
                    || !seen.insert(id.to_owned())
                    || item["status"] != "completed"
                    || !item["error"].is_null()
                {
                    return Err(E::PolicyUnsupported);
                }
            }
            cursor = reply["nextCursor"].clone();
            if cursor.is_null() {
                return Ok(());
            }
            if !cursors.insert(token(&cursor)?.to_owned()) {
                return Err(E::Protocol);
            }
        }
        Err(E::PolicyUnsupported)
    }
}

const TOOLS_V2_OMITTED: [&str; 2] = ["update_plan", "experimental_request_user_input"];

// Codex's public ToolsV2 projection (0.174.0 / 0.176.0) only serializes
// `tools.web_search` in `config/read.config.tools`, even though ConfigToml
// enforces `tools.update_plan.enabled` and
// `tools.experimental_request_user_input.enabled` directly. Combined with
// `--strict-config` (which fails startup on unrecognized keys) and
// `configWarning` rejection, require either direct projection in `config.tools`
// or an authoritative, unoverridden `sessionFlags` origin + layer entry.
fn tool_gate_disabled(response: &Value, name: &str, expected: &Value) -> bool {
    if expected != &json!({"enabled": false}) {
        return false;
    }
    let projected = response["config"]["tools"].get(name);
    if let Some(value) = projected.filter(|v| !v.is_null()) {
        return value == expected;
    }
    let key = format!("tools.{name}.enabled");
    let Some(origin) = response["origins"].get(&key).filter(|v| v.is_object()) else {
        return false;
    };
    if origin["name"] != json!({"type": "sessionFlags"}) || token(&origin["version"]).is_err() {
        return false;
    }
    let Some(layers) = response["layers"].as_array() else {
        return false;
    };
    for layer in layers {
        if layer.get("disabledReason").is_some_and(|v| !v.is_null()) {
            continue;
        }
        if layer["name"] == origin["name"] && layer["version"] == origin["version"] {
            return layer["config"]["tools"][name]["enabled"] == false;
        }
        // Any higher-precedence enabled layer defining this tool gate wins over
        // sessionFlags; fail closed if it appears before our sessionFlags layer.
        if layer["config"]["tools"]
            .get(name)
            .is_some_and(|v| !v.is_null())
        {
            return false;
        }
    }
    false
}

fn role_config(response: &Value, expected: &Value) -> bool {
    fn contains(actual: &Value, expected: &Value) -> bool {
        match expected.as_object() {
            Some(keys) if !keys.is_empty() => keys.iter().all(|(key, v)| contains(&actual[key], v)),
            _ => actual == expected,
        }
    }
    let actual = &response["config"];
    let Some(expected_map) = expected.as_object() else {
        return false;
    };
    for (key, value) in expected_map {
        if key == "tools" {
            let Some(tools) = value.as_object() else {
                return false;
            };
            for (tool_key, tool_val) in tools {
                let ok = if TOOLS_V2_OMITTED.contains(&tool_key.as_str()) {
                    tool_gate_disabled(response, tool_key, tool_val)
                } else {
                    contains(&actual["tools"][tool_key], tool_val)
                };
                if !ok {
                    return false;
                }
            }
        } else if !contains(&actual[key], value) {
            return false;
        }
    }
    actual["approval_policy"] == "never"
        && actual["sandbox_mode"] == "read-only"
        && actual["features"]["hooks"] == false
        && actual["features"]["plugins"] == false
        && actual["mcp_servers"].as_object().map(serde_json::Map::len)
            == expected["mcp_servers"]
                .as_object()
                .map(serde_json::Map::len)
        && ["plugins", "hooks"].iter().all(|k| {
            actual
                .get(*k)
                .is_none_or(|v| v.is_null() || v == &json!({}) || v == &json!([]))
        })
}
