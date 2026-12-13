//! Do not downgrade to load or infer any safety from a successful cancellation.
use super::{PermissionMode, WorkerRun};
use serde_json::{Value, json};

pub(crate) fn restore(run: &WorkerRun, init: &Value, id: &str) -> Option<Value> {
    (super::token(id)
        && run.selection.configuration.agent_id == "antigravity"
        && run.permission_mode == PermissionMode::FullAccess
        && init["protocolVersion"] == 1
        && init["agentInfo"]["name"] == "Antigravity ACP Server"
        && init["agentInfo"]["version"] == "1.5.29"
        && init["agentCapabilities"]["sessionCapabilities"]["resume"].is_object())
    .then(|| {
        json!({"method":"session/resume","params":{
            "sessionId":id,"cwd":run.cwd,"mcpServers":[]
        }})
    })
}
