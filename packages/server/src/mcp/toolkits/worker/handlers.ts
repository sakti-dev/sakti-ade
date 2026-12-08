import { Effect } from "effect";

import type { MissionToolExecutor } from "../../../mission/mission-service.ts";
import type { WorkerToolHandlers } from "./tools.ts";

/**
 * Worker toolkit handlers. The workspace id is supplied as an `Effect` so the
 * access layer can resolve it per request once `McpToolAccess` lands, without
 * these handlers importing the transport or the access declarations.
 */
export const makeWorkerHandlers = (
  executor: MissionToolExecutor,
  getWorkspaceId: Effect.Effect<string>
): WorkerToolHandlers => ({
  complete_task: (input) =>
    Effect.gen(function* completeTask() {
      const workspaceId = yield* getWorkspaceId;
      return yield* executor.completeTask(workspaceId, {
        summary: input.summary,
        workspaceId,
        ...(input.outputJson === undefined
          ? {}
          : { outputJson: input.outputJson }),
      });
    }),
  message_leader: (input) =>
    Effect.gen(function* messageLeader() {
      const workspaceId = yield* getWorkspaceId;
      return yield* executor.messageLeader(workspaceId, {
        kind: input.kind,
        message: input.message,
        workspaceId,
      });
    }),
  update_todos: (input) =>
    Effect.gen(function* updateTodos() {
      const workspaceId = yield* getWorkspaceId;
      return yield* executor.updateTodos(workspaceId, {
        todos: input.todos,
        workspaceId,
      });
    }),
});
