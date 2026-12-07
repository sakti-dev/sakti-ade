import type { McpWorkspaceKind } from "../mission/mission-service.ts";

/**
 * Built-in `/mcp` tool catalog. Tools are scoped strictly by the calling
 * workspace's role: a **Plan** session may only delegate (create/list/get
 * Missions), and a **Mission** session may only report its own lifecycle
 * transition. Any other tool name is rejected before it reaches the executor.
 */

export interface McpToolDefinition {
  readonly name: string;
  readonly description: string;
  readonly inputSchema: {
    readonly type: "object";
    readonly properties: Record<string, unknown>;
    readonly required?: readonly string[];
    readonly additionalProperties?: boolean;
  };
}

const createMissionTool: McpToolDefinition = {
  description:
    "Propose a new Mission for user confirmation (stages an Approve Mission gate on Plan; worktree allocation and the Specify turn start once the user approves). Use this instead of doing the implementation yourself.",
  inputSchema: {
    additionalProperties: false,
    properties: {
      goal: {
        description:
          "Structured Markdown brief for the Mission (use headings/bullets for Scope, Acceptance Criteria, and Constraints; rendered as Proposal.md).",
        type: "string",
      },
      harnessId: {
        description: "Optional harness override for this Mission.",
        type: "string",
      },
      name: {
        description: "Short human-readable Mission name (used for its branch).",
        type: "string",
      },
      workflow: {
        description:
          'Mission workflow tier: "full" (interactive spec/design for behavior or cross-cutting changes) or "hotfix" (autonomous fast path for clear bug fixes or small improvements without behavior/spec changes). Defaults to "full".',
        enum: ["full", "hotfix"],
        type: "string",
      },
    },
    required: ["name", "goal"],
    type: "object",
  },
  name: "create_mission",
};

const listMissionsTool: McpToolDefinition = {
  description: "List this project's Missions with their status and phase.",
  inputSchema: {
    additionalProperties: false,
    properties: {},
    type: "object",
  },
  name: "list_missions",
};

const getMissionTool: McpToolDefinition = {
  description: "Read one Mission by id (status, phase, branch, summary).",
  inputSchema: {
    additionalProperties: false,
    properties: {
      missionId: { description: "Mission workspace id.", type: "string" },
    },
    required: ["missionId"],
    type: "object",
  },
  name: "get_mission",
};

const transitionMissionTool: McpToolDefinition = {
  description:
    'Advance this Mission. `to: "build"` records your spec summary and pauses for the user\'s Approve to Build gate; `to: "review"` requests a fresh adversarial review of the branch diff; `to: "done"` completes an onboarding Mission once `.agents/scripts.json`, `AGENTS.md`, and git setup are in place.',
  inputSchema: {
    additionalProperties: false,
    properties: {
      branchName: {
        description:
          "Optional safe rename of the Mission branch (only honored while still specifying).",
        type: "string",
      },
      specSummary: {
        description:
          "Concrete Markdown implementation plan produced by specify (rendered as Plan.md in the UI).",
        type: "string",
      },
      summary: {
        description:
          'Concise Markdown summary of the workspace setup and skill preferences when completing an onboarding Mission (`to: "done"`).',
        type: "string",
      },
      to: { enum: ["build", "review", "done"], type: "string" },
      workflow: {
        description:
          'Optional workflow escalation while still specifying (`"full"` | `"hotfix"`), e.g. promoting a `hotfix` Mission to `"full"` when a spec/behavior change is discovered.',
        enum: ["full", "hotfix"],
        type: "string",
      },
    },
    required: ["to"],
    type: "object",
  },
  name: "transition_mission",
};

export const PLAN_TOOLS: readonly McpToolDefinition[] = [
  createMissionTool,
  listMissionsTool,
  getMissionTool,
];

export const MISSION_TOOLS: readonly McpToolDefinition[] = [transitionMissionTool];

/** Strict role scoping: Plan delegates, Mission reports its own lifecycle. */
export const toolsForKind = (kind: McpWorkspaceKind): readonly McpToolDefinition[] =>
  kind === "plan" ? PLAN_TOOLS : MISSION_TOOLS;

export const findTool = (kind: McpWorkspaceKind, name: string): McpToolDefinition | undefined =>
  toolsForKind(kind).find((tool) => tool.name === name);
