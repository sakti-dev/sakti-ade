import { Effect } from "effect";

import { missionError } from "../../../mission/mission-service.ts";
import type { MissionToolExecutor } from "../../../mission/mission-service.ts";
import type {
  TaskEdgeInput,
  TaskSpecInput,
} from "../../../orchestration/dag-graph.ts";
import type { MissionToolHandlers } from "./tools.ts";

/** Drop absent optionals so the executor sees the same input the old parser built. */
const toTaskSpec = (input: {
  readonly description: string;
  readonly harnessId?: string | null | undefined;
  readonly key: string;
  readonly maxRetries?: number | undefined;
  readonly outputSchemaJson?: string | null | undefined;
  readonly ownedPaths?: readonly string[] | undefined;
  readonly role?: "contract" | "worker" | "wire" | "verify" | undefined;
  readonly title: string;
  readonly todos?: readonly string[] | undefined;
}): TaskSpecInput => ({
  description: input.description,
  key: input.key,
  title: input.title,
  ...(input.harnessId === undefined ? {} : { harnessId: input.harnessId }),
  ...(input.maxRetries === undefined ? {} : { maxRetries: input.maxRetries }),
  ...(input.outputSchemaJson === undefined
    ? {}
    : { outputSchemaJson: input.outputSchemaJson }),
  ...(input.ownedPaths === undefined ? {} : { ownedPaths: input.ownedPaths }),
  ...(input.role === undefined ? {} : { role: input.role }),
  ...(input.todos === undefined ? {} : { todos: input.todos }),
});

const toTaskEdge = (input: {
  readonly fromKey: string;
  readonly kind?: "depends_on" | "contract_data" | undefined;
  readonly toKey: string;
}): TaskEdgeInput => ({
  fromKey: input.fromKey,
  toKey: input.toKey,
  ...(input.kind === undefined ? {} : { kind: input.kind }),
});

/**
 * Mission toolkit handlers. The workspace id is supplied as an `Effect` so the
 * access layer can resolve it per request once `McpToolAccess` lands, without
 * these handlers importing the transport or the access declarations.
 */
export const makeMissionHandlers = (
  executor: MissionToolExecutor,
  getWorkspaceId: Effect.Effect<string>
): MissionToolHandlers => ({
  launch_workers: (input) =>
    Effect.gen(function* launchWorkers() {
      const workspaceId = yield* getWorkspaceId;
      return yield* executor.launchWorkers(workspaceId, {
        contractSummary: input.contractSummary,
        ...(input.contractFiles === undefined
          ? {}
          : { contractFiles: input.contractFiles }),
        ...(input.edges === undefined
          ? {}
          : { edges: input.edges.map(toTaskEdge) }),
        ...(input.tasks === undefined
          ? {}
          : { tasks: input.tasks.map(toTaskSpec) }),
      });
    }),
  manage_task: (input) =>
    Effect.gen(function* manageTask() {
      const workspaceId = yield* getWorkspaceId;
      const subtasks = input.subtasks?.map(toTaskSpec);
      if (
        input.action === "split" &&
        (subtasks === undefined || subtasks.length === 0)
      ) {
        return yield* Effect.fail(
          missionError(
            "invalid_input",
            'manage_task action "split" requires subtasks'
          )
        );
      }
      return yield* executor.manageTask(workspaceId, {
        action: input.action,
        taskId: input.taskId,
        workspaceId,
        ...(input.reason === undefined ? {} : { reason: input.reason }),
        ...(subtasks === undefined ? {} : { subtasks }),
      });
    }),
  message_worker: (input) =>
    Effect.gen(function* messageWorker() {
      const workspaceId = yield* getWorkspaceId;
      return yield* executor.messageWorker(workspaceId, {
        message: input.message,
        taskId: input.taskId,
        workspaceId,
        ...(input.mode === undefined ? {} : { mode: input.mode }),
      });
    }),
  orchestration_status: () =>
    Effect.gen(function* orchestrationStatus() {
      const workspaceId = yield* getWorkspaceId;
      return yield* executor.orchestrationStatus(workspaceId);
    }),
  transition_mission: (input) =>
    Effect.gen(function* transitionMission() {
      const workspaceId = yield* getWorkspaceId;
      return yield* executor.transitionMission(workspaceId, {
        to: input.to,
        ...(input.branchName === undefined
          ? {}
          : { branchName: input.branchName }),
        ...(input.edges === undefined
          ? {}
          : { edges: input.edges.map(toTaskEdge) }),
        ...(input.specSummary === undefined
          ? {}
          : { specSummary: input.specSummary }),
        ...(input.summary === undefined ? {} : { summary: input.summary }),
        ...(input.tasks === undefined
          ? {}
          : { tasks: input.tasks.map(toTaskSpec) }),
        ...(input.workflow === undefined ? {} : { workflow: input.workflow }),
      });
    }),
});
