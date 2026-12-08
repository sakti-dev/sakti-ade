import { Schema } from "effect";
import { Tool, Toolkit } from "effect/ai";

import { MissionError } from "../../../mission/mission-service.ts";

/**
 * Plan-session toolkit: a **Plan** workspace delegates work to Missions and
 * reads their status. Parameter names, descriptions, enums, and optionality
 * mirror the flat `mcp/tools.ts` catalog so harnesses see no schema drift.
 */

const CreateMission = Tool.make("create_mission", {
  description:
    "Propose a new Mission for user confirmation (stages an Approve Mission gate on Plan; worktree allocation and the Specify turn start once the user approves). Use this instead of doing the implementation yourself.",
  failure: MissionError,
  parameters: Schema.Struct({
    goal: Schema.String.pipe(
      Schema.annotate({
        description:
          "Structured Markdown brief for the Mission (use headings/bullets for Scope, Acceptance Criteria, and Constraints; rendered as Proposal.md).",
      })
    ),
    harnessId: Schema.optional(Schema.String).pipe(
      Schema.annotate({
        description: "Optional harness override for this Mission.",
      })
    ),
    name: Schema.String.pipe(
      Schema.annotate({
        description: "Short human-readable Mission name (used for its branch).",
      })
    ),
    workflow: Schema.optional(Schema.Literals(["full", "hotfix"])).pipe(
      Schema.annotate({
        description:
          'Mission workflow tier: "full" (interactive spec/design for behavior or cross-cutting changes) or "hotfix" (autonomous fast path for clear bug fixes or small improvements without behavior/spec changes). Defaults to "full".',
      })
    ),
  }),
  success: Schema.Unknown,
});

const ListMissions = Tool.make("list_missions", {
  description: "List this project's Missions with their status and phase.",
  failure: MissionError,
  parameters: Tool.EmptyParams,
  success: Schema.Unknown,
});

const GetMission = Tool.make("get_mission", {
  description: "Read one Mission by id (status, phase, branch, summary).",
  failure: MissionError,
  parameters: Schema.Struct({
    missionId: Schema.String.pipe(
      Schema.annotate({ description: "Mission workspace id." })
    ),
  }),
  success: Schema.Unknown,
});

export const PlanToolkit = Toolkit.make(
  CreateMission,
  ListMissions,
  GetMission
);

export type PlanToolHandlers = Toolkit.HandlersFrom<
  Toolkit.Tools<typeof PlanToolkit>
>;
