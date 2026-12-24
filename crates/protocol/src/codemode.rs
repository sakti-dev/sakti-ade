//! Code Mode HTTP and live event contracts.
use serde::{Deserialize, Serialize};

pub const CODEMODE_APPROVALS_PATH: &str = "/v1/codemode/approvals";
pub const CODEMODE_ARTIFACTS_PATH: &str = "/v1/codemode/artifacts";
pub const WS_PATH: &str = "/v1/ws";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationScope {
    Plan,
    Onboarding,
    Specify,
    Worker,
    Verify,
    Subagent,
}

impl ConversationScope {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::Onboarding => "onboarding",
            Self::Specify => "specify",
            Self::Worker => "worker",
            Self::Verify => "verify",
            Self::Subagent => "subagent",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "plan" => Some(Self::Plan),
            "onboarding" => Some(Self::Onboarding),
            "specify" => Some(Self::Specify),
            "worker" => Some(Self::Worker),
            "verify" => Some(Self::Verify),
            "subagent" => Some(Self::Subagent),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodemodeScriptStatus {
    Running,
    Completed,
    Failed,
    TimedOut,
    Stalled,
    Aborted,
    Interrupted,
}

impl CodemodeScriptStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::TimedOut => "timed_out",
            Self::Stalled => "stalled",
            Self::Aborted => "aborted",
            Self::Interrupted => "interrupted",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "running" => Some(Self::Running),
            "completed" => Some(Self::Completed),
            "failed" => Some(Self::Failed),
            "timed_out" => Some(Self::TimedOut),
            "stalled" => Some(Self::Stalled),
            "aborted" => Some(Self::Aborted),
            "interrupted" => Some(Self::Interrupted),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodemodeScriptSummary {
    pub script_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub line_count: u32,
    pub status: CodemodeScriptStatus,
    pub duration_ms: Option<u64>,
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub console_output: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overflow_artifact_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    Approved,
    ApprovedForSession,
    Denied,
    ModeSwitched,
    Interrupted,
}

impl ApprovalStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::ApprovedForSession => "approved_for_session",
            Self::Denied => "denied",
            Self::ModeSwitched => "mode_switched",
            Self::Interrupted => "interrupted",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "pending" => Some(Self::Pending),
            "approved" => Some(Self::Approved),
            "approved_for_session" => Some(Self::ApprovedForSession),
            "denied" => Some(Self::Denied),
            "mode_switched" => Some(Self::ModeSwitched),
            "interrupted" => Some(Self::Interrupted),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingApprovalCard {
    pub approval_id: String,
    pub scope: ConversationScope,
    pub conversation_id: String,
    pub turn_id: String,
    pub script_id: String,
    pub tool_name: String,
    pub title: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_mode: Option<String>,
    pub can_switch_mode: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub can_approve_for_session: bool,
    pub status: ApprovalStatus,
    pub created_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    ApproveOnce,
    ApproveForSession,
    Deny,
    SwitchMode,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalDecisionRequest {
    pub decision: ApprovalDecision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalDecisionResponse {
    pub approval_id: String,
    pub status: ApprovalStatus,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodemodeOverflowSlice {
    pub artifact_id: String,
    pub content: String,
    pub offset_bytes: u64,
    pub returned_bytes: u64,
    pub total_bytes: u64,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CodemodeWsClientMessage {
    Subscribe {
        scope: ConversationScope,
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after_seq: Option<u64>,
    },
    Unsubscribe {
        scope: ConversationScope,
        id: String,
    },
    Ping {
        ts_ms: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodemodeWsEnvelope {
    pub seq: u64,
    pub scope: ConversationScope,
    pub id: String,
    pub turn_id: String,
    pub ts_ms: u64,
    pub event: CodemodeWsEvent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetryOwner {
    Host,
    Provider,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CodemodeWsEvent {
    TurnStarted,
    IndexPreparing,
    IndexReady,
    RetryWaiting {
        owner: RetryOwner,
        attempt: u32,
        limit: Option<u32>,
        delay_ms: Option<u64>,
    },
    RetryFinished,
    TextDelta {
        delta: String,
    },
    ThinkingDelta {
        delta: String,
    },
    ToolStarted {
        tool: crate::ToolActivity,
    },
    ToolUpdated {
        tool: crate::ToolActivity,
    },
    ToolFinished {
        tool: crate::ToolActivity,
    },
    ToolSessionApproved {
        ordinal: u32,
    },
    ToolDispatched {
        ordinal: u32,
    },
    ScriptUpdated {
        script: CodemodeScriptSummary,
    },
    SubagentUpdated {
        run: crate::SubagentRun,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ordinal: Option<u32>,
    },
    ApprovalPending {
        approval: PendingApprovalCard,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ordinal: Option<u32>,
    },
    ApprovalResolved {
        approval_id: String,
        status: ApprovalStatus,
    },
    TurnFinished {
        status: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error_detail: Option<String>,
    },
    ResyncRequired {
        reason: String,
    },
    Pong {
        ts_ms: u64,
    },
}
