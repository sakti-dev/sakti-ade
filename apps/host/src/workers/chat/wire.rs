use sakti_protocol::TurnActivity;
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SendMessage {
    pub attempt_id: String,
    pub request_id: String,
    pub text: String,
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
}

#[derive(Serialize)]
pub(super) struct WorkerReply {
    pub generation: u64,
    pub message_sequence: Option<u64>,
    pub text: String,
    pub running: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_origin: Option<&'static str>,
    pub error_code: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity: Option<TurnActivity>,
}

#[derive(Serialize)]
pub(super) struct WorkerChat {
    pub mission_id: String,
    pub build_id: String,
    pub slice_id: String,
    pub attempt_id: Option<String>,
    pub chat_state: Option<String>,
    pub can_send: bool,
    pub messages: Vec<ChatMessage>,
    pub replies: Vec<WorkerReply>,
    pub next_message_cursor: Option<u64>,
    pub next_reply_cursor: Option<u64>,
}
