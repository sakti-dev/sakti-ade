import { FiArrowLeft, FiFileText, FiGitBranch, FiX } from "solid-icons/fi";
import { createMemo, Show } from "solid-js";

import { Markdown } from "~/domains/chat/components/markdown";
import { BranchSelect } from "~/domains/workspace/components/branch-select";
import { BuildModeSplitButton } from "~/domains/workspace/components/build-mode-split-button";
import {
  activeWorkspace,
  approveMissionCreation,
  dismissMissionCreation,
  isMissionActionPending,
  planApproval,
  planWorkspaceId,
  proposalBaseBranchFor,
  setProposalBaseBranch,
} from "~/domains/workspace/stores/workspace-store";

import { activateTab, CHAT_TAB_ID } from "../stores/tabs-store";

const formatProposalMarkdown = (name: string, goal: string): string => {
  const trimmed = goal.trim();
  if (trimmed.length === 0) {
    return `# ${name}`;
  }
  const heading = `# ${name.trim()}`;
  return trimmed === heading || trimmed.startsWith(`${heading}\n`)
    ? trimmed
    : `${heading}\n\n${trimmed}`;
};

/**
 * Virtual Markdown viewer tab (`spec:plan`) rendering either the Plan
 * Mission proposal (`Proposal.md`) or a Mission's Specify plan (`Plan.md`).
 */
export const SpecViewer = () => {
  const active = createMemo(() => activeWorkspace());
  const proposal = createMemo(() => {
    if (active().type !== "plan") {
      return null;
    }
    const gate = planApproval();
    return gate?.kind === "approve_mission" ? gate : null;
  });
  const mission = createMemo(() => {
    const current = active();
    return current.type === "mission" ? current.mission : null;
  });

  const markdownText = createMemo(() => {
    const pendingProposal = proposal();
    if (pendingProposal !== null) {
      return formatProposalMarkdown(pendingProposal.name, pendingProposal.goal);
    }
    const current = mission();
    if (current === null) {
      return "";
    }
    if (current.approval?.kind === "approve_build") {
      return current.approval.specSummary;
    }
    return current.specSummary ?? "";
  });

  const isBuildGateOpen = createMemo(() => mission()?.approval?.kind === "approve_build");
  const isProposalView = createMemo(() => active().type === "plan" && proposal() !== null);
  const planBusy = () => isMissionActionPending(planWorkspaceId());

  const handleDismissProposal = async (): Promise<void> => {
    const planId = planWorkspaceId();
    if (!planId) {
      return;
    }
    await dismissMissionCreation(planId);
    activateTab(CHAT_TAB_ID);
  };

  return (
    <div class="bg-background flex h-full min-h-0 flex-col" data-testid="spec-viewer">
      <header class="border-border bg-card/85 sticky top-0 z-10 flex items-center justify-between gap-3 border-b px-4 py-2.5 backdrop-blur-sm">
        <div class="flex min-w-0 items-center gap-2.5">
          <button
            class="border-border text-muted-foreground hover:bg-accent hover:text-foreground inline-flex cursor-pointer items-center gap-1 rounded-md border px-2 py-1 text-xs transition-colors"
            onClick={() => activateTab(CHAT_TAB_ID)}
            type="button"
          >
            <FiArrowLeft aria-hidden="true" size={12} />
            Chat
          </button>
          <span class="text-muted-foreground inline-flex shrink-0 items-center gap-1.5 text-xs font-medium">
            <Show fallback={<FiFileText aria-hidden="true" size={13} />} when={isProposalView()}>
              <FiGitBranch aria-hidden="true" size={13} />
            </Show>
            <span class="text-foreground font-semibold">
              {isProposalView() ? "Proposal.md" : "Plan.md"}
            </span>
          </span>
          <Show when={proposal()?.branchPreview ?? mission()?.branch}>
            {(branch) => (
              <span class="border-border bg-secondary text-muted-foreground truncate rounded border px-1.5 py-0.5 font-mono text-[10.5px]">
                {branch()}
              </span>
            )}
          </Show>
          <Show when={proposal()?.workflow ?? mission()?.workflow}>
            {(wf) => (
              <span class="border-border bg-secondary text-muted-foreground rounded border px-1.5 py-0.5 text-[10px] font-medium uppercase tracking-wide">
                {wf()}
              </span>
            )}
          </Show>
          <Show
            fallback={<span class="text-muted-foreground text-[11px]">ADE Spec</span>}
            when={proposal()}
          >
            {(pending) => (
              <BranchSelect
                disabled={planBusy()}
                onChange={(branch) => setProposalBaseBranch(planWorkspaceId(), branch)}
                value={proposalBaseBranchFor(planWorkspaceId(), pending().baseBranch)}
                workspaceId={planWorkspaceId()}
              />
            )}
          </Show>
        </div>
        <div class="flex shrink-0 items-center gap-1.5">
          <Show when={proposal()}>
            <button
              class="border-border text-muted-foreground hover:bg-accent hover:text-foreground inline-flex cursor-pointer items-center gap-1.5 rounded-md border px-2.5 py-1 text-xs font-medium transition-colors disabled:cursor-not-allowed disabled:opacity-60"
              disabled={planBusy()}
              onClick={() => void handleDismissProposal()}
              type="button"
            >
              <FiX aria-hidden="true" size={12} />
              Dismiss
            </button>
            <button
              class="border-primary bg-primary hover:not-disabled:bg-primary/90 inline-flex cursor-pointer items-center gap-1.5 rounded-md border px-2.5 py-1 text-xs font-medium text-white transition-colors disabled:cursor-not-allowed disabled:opacity-60"
              disabled={planBusy()}
              onClick={() => void approveMissionCreation(planWorkspaceId())}
              type="button"
            >
              Create Mission
              <kbd class="rounded bg-white/15 px-1 py-0.5 font-mono text-[10px] leading-none text-white/90">
                ⌘↵
              </kbd>
            </button>
          </Show>
          <Show when={mission()}>
            {(current) => (
              <Show when={isBuildGateOpen()}>
                <BuildModeSplitButton missionId={current().id} />
              </Show>
            )}
          </Show>
        </div>
      </header>
      <div class="min-h-0 flex-1 overflow-y-auto px-6 py-6">
        <div class="mx-auto w-full max-w-[760px]">
          <Show
            fallback={
              <p class="text-muted-foreground text-sm">
                {active().type === "plan"
                  ? "No Mission proposal staged on Plan."
                  : "No specification recorded for this Mission yet."}
              </p>
            }
            when={markdownText().trim().length > 0}
          >
            <Markdown text={markdownText()} />
          </Show>
        </div>
      </div>
    </div>
  );
};
