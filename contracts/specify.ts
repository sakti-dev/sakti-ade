/** Shared structural wire shapes; API decoders must also validate semantic invariants. */
import type { AgentSelection } from "./agent-selection";
import type { ChatActivity } from "./chat";
export type MissionTurnStatus =
  | "queued"
  | "running"
  | "completed"
  | "failed"
  | "interrupted"
  | "cancelled";
export type MissionTurnOrigin = "approval" | "message";
export type MissionTurnError =
  | "harness_unavailable"
  | "harness_auth_required"
  | "harness_failed"
  | "harness_timeout"
  | "reply_too_large"
  | "host_interrupted"
  | "user_cancelled"
  | "unsupported_configuration"
  | "policy_unsupported";
export type SpecificationOrigin = "user" | "leader";
export type SpecificationConflictCode = "specification_conflict" | "specification_not_approved";
export interface MissionTurn {
  turn_id: string;
  request_id: string | null;
  origin: MissionTurnOrigin;
  user_text: string;
  assistant_text: string;
  activity?: ChatActivity;
  status: MissionTurnStatus;
  error_code: MissionTurnError | null;
  selection: AgentSelection;
}
export interface MissionConversation {
  mission_id: string;
  conversation_id: string;
  can_message_leader: boolean;
  default_selection: AgentSelection;
  turns: MissionTurn[];
}
export interface SubmitMissionTurn {
  request_id: string;
  text: string;
  selection: AgentSelection | null;
  recovery_build_id?: string;
}
export interface CancelMissionTurn {
  request_id: string;
  expected_turn_id: string;
}
export interface ProjectSpecification {
  project_id: string;
  markdown: string;
}
export interface SpecificationContent {
  markdown: string;
  projects: ProjectSpecification[];
  verification_check?: { script: string; source?: "mission_worktree" };
}
export interface VerificationCheckSnapshot {
  project_id: string;
  path: string;
  sha256: string;
  text: string;
}
export interface SpecificationRevision {
  mission_id: string;
  revision: number;
  origin: SpecificationOrigin;
  source_turn_id: string | null;
  content: SpecificationContent;
}
export interface MissionSpecification {
  mission_id: string;
  current: SpecificationRevision | null;
  approved_revision: number | null;
}
export interface SaveSpecification {
  request_id: string;
  expected_revision: number;
  content: SpecificationContent;
}
export interface ApproveSpecification {
  request_id: string;
  revision: number;
}
export interface SpecificationConflict {
  code: SpecificationConflictCode;
  specification: MissionSpecification;
}
