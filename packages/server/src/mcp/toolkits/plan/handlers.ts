import { Effect } from "effect";

import { missionError } from "../../../mission/mission-service.ts";
import type { MissionToolExecutor } from "../../../mission/mission-service.ts";
import type { PlanToolHandlers } from "./tools.ts";

/**
 * Plan toolkit handlers. The workspace id is supplied as an `Effect` so the
 * access layer can resolve it per request once `McpToolAccess` lands, without
 * these handlers importing the transport or the access declarations.
 */
export const makePlanHandlers = (
  executor: MissionToolExecutor,
  getWorkspaceId: Effect.Effect<string>
): PlanToolHandlers => ({
  create_mission: (input) =>
    Effect.gen(function* createMission() {
      const workspaceId = yield* getWorkspaceId;
      return yield* executor.createMission(workspaceId, {
        goal: input.goal,
        name: input.name,
        ...(input.harnessId === undefined
          ? {}
          : { harnessId: input.harnessId }),
        ...(input.workflow === undefined ? {} : { workflow: input.workflow }),
      });
    }),
  get_mission: (input) =>
    Effect.gen(function* getMission() {
      const workspaceId = yield* getWorkspaceId;
      const mission = yield* executor.getMission(workspaceId, input.missionId);
      if (mission === null) {
        return yield* Effect.fail(
          missionError("unknown_mission", `unknown mission: ${input.missionId}`)
        );
      }
      return { mission };
    }),
  list_missions: () =>
    Effect.gen(function* listMissions() {
      const workspaceId = yield* getWorkspaceId;
      const missions = yield* executor.listMissions(workspaceId);
      return { missions };
    }),
});
