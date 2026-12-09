export * from "./db/schema.ts";
export { openDb } from "./db/db.ts";
export { normalizeConfigOptions } from "./harness/acp-config-options.ts";
export {
  ACP_DIALECTS,
  ACP_HARNESS_IDS,
  ANTIGRAVITY_SIGN_IN_HINT,
  antigravityDialect,
  dialectForHarnessId,
  extractSecurityWarning,
  isAcpHarnessId,
  isRecoverableSessionLoss,
  mapHarnessError,
  vibeDialect,
} from "./harness/acp-dialect.ts";
export type {
  AcpDialect,
  AcpHarnessId,
  BuiltinAcpHarnessId,
  InstructionsDelivery,
  ResumePreference,
} from "./harness/acp-dialect.ts";
export { makeNoopHarnessInstaller } from "./harness/harness-contracts.ts";
export type {
  HarnessCompatibilityVerdict,
  HarnessInstallProgress,
  HarnessInstallResult,
  HarnessInstaller,
  HarnessPreflightResult,
  ManagedInstallStatus,
  RegisteredProviderSpec,
} from "./harness/harness-contracts.ts";
export {
  checkCompatibility,
  VERIFIED_ACP_REGISTRY_AGENTS,
} from "./harness/harness-compatibility.ts";
export { createHarnessInstaller } from "./harness/harness-installer.ts";
export type {
  HarnessInstallerOptions,
  HarnessInstallerPlatform,
} from "./harness/harness-installer.ts";
export { runHarnessPreflight, verifyHarnessConnection } from "./harness/harness-preflight.ts";
export {
  createHarnessRegistry,
  harnessBinaryCandidates,
  probeHarnessInitialize,
  scrubAntigravityAcpEnvironment,
} from "./harness/harness-registry.ts";
export type {
  CreateHarnessRegistryOptions,
  HarnessDescriptor,
  HarnessLaunchRequest,
  HarnessProbe,
  HarnessProbeResult,
  HarnessRegistry,
  HarnessResolvedLaunch,
} from "./harness/harness-registry.ts";
export {
  AcpContextTimeline,
  type AcpContextUsage,
  type CompactionOutcome,
} from "./harness/context-timeline.ts";
export { HistoryError, HistoryStore, planWorkspaceId } from "./history/history-store.ts";
export {
  DEFAULT_PROFILE_ID,
  DEFAULT_PROFILE_SEEDS,
  isProfileRoleId,
  normalizeProfileRoles,
  resolveProfileRole,
  roleForWorkspace,
} from "./profiles/profile-roles.ts";
export type { ProfileSeed } from "./profiles/profile-roles.ts";
export { discoverHarnessConfigOptions } from "./harness/harness-discovery.ts";
export type { DiscoverHarnessInput } from "./harness/harness-discovery.ts";
export type { WorkspaceConfigPrefs, WorkspaceLocation } from "./history/history-store.ts";
export { ChatHub, ChatHubError } from "./hub/chat-hub.ts";
export { ScriptRunner, ScriptRunnerError } from "./scripts/script-runner.ts";
export type { ScriptRunnerEvent } from "./scripts/script-runner.ts";
export { TerminalError, TerminalManager } from "./terminal/terminal-manager.ts";
export type {
  OpenTerminalInput,
  PtyProcess,
  PtySpawner,
  PtySpawnOptions,
  TerminalManagerEvent,
} from "./terminal/terminal-manager.ts";
export { parseScriptsConfig, readScriptsConfig } from "./scripts/scripts-config.ts";
export { inspectOnboarding } from "./workspace/onboarding.ts";
export {
  MAX_VERIFY_ROUNDS,
  parseVerifyVerdict,
  VERIFY_VERDICT_ISSUES,
  VERIFY_VERDICT_PASS,
} from "./mission/mission-prompts.ts";
export { MissionError, missionError } from "./mission/mission-service.ts";
export { mcpWorkspaceKindFor } from "./mission/mission-service.ts";
export { contractFilesOf, OrchestrationStore } from "./orchestration/orchestration-store.ts";
export type {
  AttemptFailureOutcome,
  CompleteTaskInput,
  CompleteTaskOutcome,
  CreateRunWithGraphInput,
  CreatedRunGraph,
  IdempotentReceiptInput,
  OrchestrationArtifactRow,
  OrchestrationAttemptRow,
  OrchestrationAttemptStatus,
  OrchestrationDb,
  OrchestrationEdgeInput,
  OrchestrationEdgeKind,
  OrchestrationEdgeRow,
  OrchestrationFailedStage,
  OrchestrationLiveness,
  OrchestrationMessageKind,
  OrchestrationMessageRow,
  OrchestrationMessageSender,
  OrchestrationMode,
  OrchestrationRunRow,
  OrchestrationRunSnapshot,
  OrchestrationRunStatus,
  OrchestrationTaskInput,
  OrchestrationTaskRole,
  OrchestrationTaskRow,
  OrchestrationTaskStatus,
  RecordAttemptFailureInput,
  RecordAttemptStartInput,
  RecordMessageInput,
} from "./orchestration/orchestration-store.ts";
export {
  buildSequentialOrchestrationSnapshot,
  type SequentialOrchestrationInput,
} from "./mission/orchestration-snapshot.ts";
export type {
  CreateMissionInput,
  CreateMissionResult,
  ManageTaskInput,
  McpWorkspaceKind,
  MessageLeaderInput,
  MessageWorkerInput,
  MissionActionOutcome,
  MissionToolExecutor,
  TransitionMissionInput,
} from "./mission/mission-service.ts";
export {
  allocateWorkerWorktree,
  commitMissionContractChanges,
  integrateWorkerAttempt,
  removeWorkerWorktree,
  workerSlug,
} from "./orchestration/branch-integrator.ts";
export type {
  AllocateWorkerWorktreeInput,
  AllocateWorkerWorktreeResult,
  CommitMissionContractChangesInput,
  CommitMissionContractChangesResult,
  IntegrateWorkerAttemptInput,
  IntegrateWorkerAttemptResult,
  RemoveWorkerWorktreeInput,
} from "./orchestration/branch-integrator.ts";
export { findTool, toolsForKind } from "./mcp/tools.ts";
export type { McpToolDefinition } from "./mcp/tools.ts";
export { handleMcpMessage, MCP_PROTOCOL_VERSION, toMcpHttpResponse } from "./mcp/mcp-server.ts";
export {
  archiveMissionWorktree,
  createMissionWorktree,
  mergeMissionBranch,
  missionSlug,
  previewMissionWorktree,
  renameMissionBranch,
} from "./worktree/worktree-manager.ts";
export { handleHttpRequest, makeToken } from "./server/chat-server.ts";
export { startRuntime, startRuntimeAsync } from "./runtime.ts";
export type { RuntimeHandle, RuntimeOptions } from "./runtime.ts";
export * from "./protocol.ts";
