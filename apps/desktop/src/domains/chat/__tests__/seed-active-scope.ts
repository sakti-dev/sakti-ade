import { flush } from "solid-js";

import { setActiveProjectId } from "~/domains/project/stores/project-store";
import {
  planWorkspaceIdFor,
  setActiveWorkspaceId,
  setProjectWorkspaces,
} from "~/domains/workspace/stores/workspace-store";

/**
 * Seeds the project/workspace stores with a single "sakti-code" Plan so the
 * chat scope (`activeContextKey`) resolves to "sakti-code:plan" without a
 * live server. Stores are module-level; tests share it.
 */
export const seedActiveChatScope = (): void => {
  setProjectWorkspaces("sakti-code", [
    {
      branch: null,
      id: planWorkspaceIdFor("sakti-code"),
      kind: "plan",
      baseBranch: null,
      goal: null,
      overridesProfile: false,
      pendingApproval: null,
      phase: "done",
      reviewRound: 0,
      specSummary: null,
      name: "Plan",
      projectId: "sakti-code",
      status: "todo",
      worktreePath: "~/CODE/sakti-code-new",
    },
  ]);
  setActiveProjectId("sakti-code");
  setActiveWorkspaceId(planWorkspaceIdFor("sakti-code"));
  flush();
};
