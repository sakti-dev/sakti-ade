use sakti_protocol::{AgentSelection, TurnActivity};
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
pub(super) struct HandoffReceipt {
    pub mission_id: String,
    pub build_id: String,
    pub slice_id: String,
    pub attempt_id: String,
    pub handoff: Option<Handoff>,
}

#[derive(Serialize)]
pub(super) struct Handoff {
    pub title: String,
    pub objective: String,
    pub project_id: String,
    pub depends_on: Vec<String>,
    pub requirements: crate::worker_execution::handoff::Requirements,
    pub specification_revision: u32,
    pub specification: String,
    pub project_scope: Option<String>,
    pub references: Vec<crate::builds::reference_delivery::ResolvedReference>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SendMessage {
    pub attempt_id: String,
    pub request_id: String,
    pub text: String,
    pub selection: Option<AgentSelection>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FinishChat {
    pub attempt_id: String,
    pub request_id: String,
}

pub(super) struct Page {
    pub attempt_id: Option<String>,
    pub after_message: u64,
    pub after_reply: u64,
    pub limit: usize,
}

#[derive(Serialize)]
pub(super) struct ChatMessage {
    pub sequence: u64,
    pub attempt_id: String,
    pub request_id: String,
    pub text: String,
    pub status: String,
    pub reply_generation: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<AgentSelection>,
}

#[derive(Serialize)]
pub(super) struct WorkerReply {
    pub generation: u64,
    pub operation_id: String,
    pub message_sequence: Option<u64>,
    pub text: String,
    pub running: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_origin: Option<&'static str>,
    pub error_code: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity: Option<TurnActivity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_change: Option<ModelChange>,
}

#[derive(Serialize)]
pub(super) struct ModelChange {
    pub from: AgentSelection,
    pub to: AgentSelection,
}

#[derive(Serialize)]
pub(super) struct WorkerChat {
    pub mission_id: String,
    pub build_id: String,
    pub slice_id: String,
    pub attempt_id: Option<String>,
    pub chat_state: Option<String>,
    pub can_send: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_control: Option<UserControl>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<AgentSelection>,
    pub messages: Vec<ChatMessage>,
    pub replies: Vec<WorkerReply>,
    pub next_message_cursor: Option<u64>,
    pub next_reply_cursor: Option<u64>,
}

#[derive(Serialize)]
pub(super) struct UserControl {
    pub state: String,
    pub can_stop: bool,
    pub can_resume: bool,
    pub can_request_help: bool,
    pub help_requested: bool,
}
