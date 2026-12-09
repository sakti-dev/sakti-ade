import { Effect } from "effect";

import { missionError } from "../../../mission/mission-service.ts";
import type { MissionToolExecutor } from "../../../mission/mission-service.ts";
import type { ExploreToolHandlers } from "./tools.ts";

export const makeExploreHandlers = (
  executor: MissionToolExecutor,
  getWorkspaceId: Effect.Effect<string>
): ExploreToolHandlers => ({
  explore: (input) =>
    Effect.gen(function* explore() {
      const workspaceId = yield* getWorkspaceId;
      if (executor.explore === undefined) {
        return yield* Effect.fail(
          missionError("invalid_input", "explore subagent is not configured")
        );
      }
      return yield* executor.explore(workspaceId, {
        task: input.task,
        ...(input.cwd === undefined ? {} : { cwd: input.cwd }),
      });
    }),
});
