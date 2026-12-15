//! Restore framing only. Never interpret a generic app-server error as missing.
use super::{PermissionMode, WorkerRun};
use serde_json::{Value, json};

pub(crate) fn restore(run: &WorkerRun, id: &str) -> Option<Value> {
    let c = &run.selection.configuration;
    if !super::token(id)
        || c.agent_id != "codex"
        || run.permission_mode != PermissionMode::FullAccess
    {
        return None;
    }
    let mut config = json!({"mcp_servers":{}});
    if let Some(effort) = c.options.get("reasoning_effort") {
        config["model_reasoning_effort"] = json!(effort);
    }
    Some(json!({"method":"thread/resume","params":{
        "threadId":id,"excludeTurns":true,"cwd":run.cwd,"model":c.model,"modelProvider":"openai",
        "approvalPolicy":"never","approvalsReviewer":"user","sandbox":"danger-full-access",
        "config":config
    }}))
}

// The existing account, catalog and effective configuration checks still apply.
// No active/interrupted turn, pending approval, or malformed history is idle.
pub(crate) fn idle(thread: &Value, run: &WorkerRun, id: &str) -> bool {
    thread["id"] == id
        && thread["cwd"] == json!(run.cwd)
        && thread["status"]["type"] == "idle"
        && thread["turns"].as_array().is_some_and(|turns| {
            turns.len() <= 256 && turns.iter().all(|t| t["status"] == "completed")
        })
}
