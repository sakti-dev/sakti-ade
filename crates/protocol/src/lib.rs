//! Types shared by Sakti processes at the wire boundary.

use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u16 = 1;
pub const HEALTH_PATH: &str = "/v1/health";
pub const DEFAULT_HOST_ADDR: &str = "127.0.0.1:47735";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostStatus {
    Ok,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthResponse {
    pub protocol_version: u16,
    pub status: HostStatus,
}

impl HealthResponse {
    pub const fn ready() -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            status: HostStatus::Ok,
        }
    }
}

mod codemode;
pub use codemode::*;

mod exploration;
mod plan;
mod project;

pub use exploration::EXPLORATIONS_PATH;
pub use exploration::Exploration;
pub use exploration::ExplorationHttpError;
pub use exploration::ExplorationHttpErrorCode;
pub use plan::{
    PLAN_PATH, PLAN_TURNS_PATH, PlanHttpError, PlanHttpErrorCode, PlanModels, PlanProject,
    PlanSnapshot, PlanTurn, PlanTurnErrorCode, PlanTurnStatus, SubmitPlanTurn,
};
pub use project::{
    CloneProject, PROJECTS_PATH, Project, ProjectHttpError, ProjectHttpErrorCode, ProjectSnapshot,
    RegisterProject,
};

mod agent;
pub use agent::{
    AGENT_PREFERENCES_PATH, AGENT_PROFILES_PATH, AGENT_ROLE_CAPABILITIES_PATH, AGENTS_PATH,
    AgentAvailability, AgentCatalog, AgentConfiguration, AgentDescriptor, AgentModel, AgentOption,
    AgentPreference, AgentPreferences, AgentProfile, AgentProfiles, AgentRoleCapabilities,
    AgentRoleCapability, AgentRoleReadiness, AgentSelection, CreateAgentProfile,
    RecordAgentSelection, UpdateAgentPreferences,
};

mod mission;
pub use mission::{
    ApprovalResult, ApproveMissionProposal, ChangedProposalProject, CreateMissionProposal,
    LeaderAttempt, LeaderAttemptStatus, MISSION_PROPOSALS_PATH, MISSIONS_PATH, Mission,
    MissionBoard, MissionBrief, MissionCard, MissionCardProject, MissionCardStatus, MissionColumn,
    MissionDetail, MissionPhase, MissionProposal, MissionProposals, Missions, OnboardingMission,
    OnboardingWorkflow, ProposalConflict, ProposalConflictCode, ProposalInput, ProposalProject,
    ProposalProjectInput, ProposalStatus, RetryMissionLeader, ReviseMissionProposal,
};

pub use agent::{ServiceError, ServiceErrorCode};

mod specify;
pub use specify::{
    ApproveSpecification, CancelMissionTurn, Deliverable, DeliverableValidationCode,
    DeliverableValidationError, MissionConversation, MissionSpecification, MissionTurn,
    MissionTurnError, MissionTurnOrigin, MissionTurnStatus, ProjectSpecification,
    SaveSpecification, SpecificationConflict, SpecificationContent, SpecificationOrigin,
    SpecificationRevision, SubmitMissionTurn, VerificationCheck, VerificationCheckSnapshot,
    VerificationCheckSource, validate_deliverables,
};

mod build;
pub use build::{
    ApproveBuild, BuildConflict, BuildPreparation, BuildPreparationError, BuildPreparationStatus,
    BuildPreview, BuildWorktree, RetryBuildPreparation, WorktreePreparationStatus,
};

mod installation;
pub use installation::{
    AgentInstallError, AgentInstallState, AgentInstallation, AgentProbe, AgentProbeStatus,
    InstallAgentRequest,
};

pub use specify::SpecificationConflictCode;

pub use build::BuildConflictCode;

mod turn_activity;
pub use turn_activity::{SubagentRun, ToolActivity, ToolKind, ToolStatus, TurnActivity};

mod skills;
pub use skills::{
    InstallSkill, LOCAL_SKILLS_PATH, LocalSkill, LocalSkills, MANAGED_SKILLS_PATH, ManagedSkill,
    ManagedSkills, SetSkillEnabled,
};

mod orchestration;
pub use orchestration::{
    ApproveOrchestration, LaunchOrchestration, OrchestrationCoverage, OrchestrationMode,
    OrchestrationModes, OrchestrationStep, OrchestrationSubmission, OrchestrationTodo,
    ParallelPlan, SequentialPlan, SliceHandoff, SubmitOrchestration,
};
