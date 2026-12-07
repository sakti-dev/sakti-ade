import type { ApproveMissionGateDto, MissionWorkflow } from "@sakti-code/server";
import {
  FiAlertTriangle,
  FiCheck,
  FiEdit2,
  FiExternalLink,
  FiFileText,
  FiGitBranch,
  FiTerminal,
  FiX,
} from "solid-icons/fi";
import { createMemo, Show, untrack } from "solid-js";

import { openPlanSpecTab } from "~/domains/tabs/stores/tabs-store";
import { cn } from "~/shared/lib/cn";

import {
  activeWorkspace,
  activeWorkspaceId,
  approveMissionCreation,
  dismissMissionCreation,
  isMissionActionPending,
  markMissionDone,
  missionFeedbackFor,
  planApproval,
  planWorkspaceId,
  proposalBaseBranchFor,
  setProposalBaseBranch,
} from "../stores/workspace-store";
import type { Mission } from "../stores/workspace-store";
import { BranchSelect } from "./branch-select";
import { BuildModeSplitButton } from "./build-mode-split-button";

const secondaryButtonClass = cn(
  "border-border text-muted-foreground hover:bg-accent hover:text-foreground inline-flex cursor-pointer items-center gap-1.5 rounded-md border px-2.5 py-1 text-xs font-medium transition-colors disabled:cursor-not-allowed disabled:opacity-60",
);

const WorkflowBadge = (props: { readonly workflow?: MissionWorkflow | undefined }) => {
  const value = () => props.workflow ?? "full";
  return (
    <span
      class={cn(
        "rounded border px-1.5 py-0.5 text-[10px] font-medium uppercase tracking-wide",
        value() === "hotfix"
          ? "border-amber-500/40 bg-amber-500/10 text-amber-300"
          : "border-border bg-secondary text-muted-foreground",
      )}
      data-testid="mission-workflow-badge"
    >
      {value()}
    </span>
  );
};

const focusComposerInput = (): void => {
  if (typeof document === "undefined") {
    return;
  }
  const textarea = document.querySelector<HTMLTextAreaElement>(
    '[data-testid="chat-input"], textarea',
  );
  textarea?.focus();
};

const isOnboardingMission = (mission: Mission): boolean =>
  mission.workflow === "onboarding" || mission.phase === "onboarding";

/**
 * Compact controls for an Onboarding Mission: setup runs directly on the
 * project root, so there is no Approve to Build gate and no merge action —
 * just a status line and `Mark Done` while the run is in progress.
 */
const OnboardingMissionCard = (props: { readonly mission: Mission }) => {
  const busy = () => isMissionActionPending(props.mission.id);
  const done = () => props.mission.status === "done";

  return (
    <section
      aria-label="Onboarding Mission"
      class="border-border bg-card flex flex-col gap-2.5 rounded-lg border px-3.5 py-3"
      data-testid="onboarding-mission"
    >
      <div class="flex items-center gap-2">
        <span class="bg-primary/15 text-primary inline-flex h-5 w-5 shrink-0 items-center justify-center rounded">
          <FiTerminal aria-hidden="true" size={12} />
        </span>
        <span class="text-foreground min-w-0 truncate text-xs font-semibold">
          {props.mission.name}
        </span>
        <span class="text-muted-foreground text-[11px]">Workspace setup</span>
        <span class="border-border bg-secondary text-muted-foreground ml-auto rounded border px-1.5 py-0.5 font-mono text-[10.5px]">
          onboarding
        </span>
      </div>
      <p class="text-muted-foreground line-clamp-2 min-w-0 flex-1 text-xs leading-relaxed">
        {props.mission.goal ??
          "Set up git, AGENTS.md, .agents/scripts.json, and workflow skill preferences."}
      </p>
      <div class="border-border/70 flex flex-wrap items-center justify-between gap-2 border-t pt-2">
        <span class="text-muted-foreground text-[11px]">
          {done() ? "Setup complete" : "Runs directly on the project root"}
        </span>
        <Show when={!done()}>
          <button
            class="border-primary bg-primary hover:not-disabled:bg-primary/90 inline-flex cursor-pointer items-center gap-1.5 rounded-md border px-2.5 py-1 text-xs font-medium text-white transition-colors disabled:cursor-not-allowed disabled:opacity-60"
            data-testid="onboarding-mark-done"
            disabled={busy()}
            onClick={() => void markMissionDone(props.mission.id)}
            type="button"
          >
            <FiCheck aria-hidden="true" size={12} />
            Mark Done
          </button>
        </Show>
      </div>
    </section>
  );
};

const MissionFeedbackBanner = (props: { readonly workspaceId: string }) => {
  const feedback = () => missionFeedbackFor(props.workspaceId);
  return (
    <Show when={feedback()}>
      {(entry) => (
        <p
          class={cn(
            "flex items-start gap-1.5 rounded-md border px-2.5 py-1.5 text-[11.5px] leading-relaxed",
            entry().tone === "conflict"
              ? "border-amber-500/40 bg-amber-500/10 text-amber-300"
              : "border-destructive/40 bg-destructive/10 text-destructive",
          )}
          data-testid="mission-feedback"
          role="status"
        >
          <span class="mt-0.5 inline-flex shrink-0">
            <FiAlertTriangle aria-hidden="true" size={12} />
          </span>
          <span class="min-w-0">{entry().message}</span>
        </p>
      )}
    </Show>
  );
};

const ApproveMissionCard = (props: {
  readonly approval: ApproveMissionGateDto;
  readonly planId: string;
}) => {
  const busy = () => isMissionActionPending(props.planId);

  return (
    <section
      aria-label="Approve Mission"
      class="border-border bg-card flex flex-col gap-2.5 rounded-lg border px-3.5 py-3"
      data-testid="approve-mission"
    >
      <div class="flex items-center gap-2">
        <span class="bg-primary/15 text-primary inline-flex h-5 w-5 shrink-0 items-center justify-center rounded">
          <FiGitBranch aria-hidden="true" size={12} />
        </span>
        <span class="text-foreground min-w-0 truncate text-xs font-semibold">
          {props.approval.name}
        </span>
        <span class="text-muted-foreground text-[11px]">Mission proposal</span>
        <WorkflowBadge workflow={props.approval.workflow} />
        <span class="border-border bg-secondary text-muted-foreground ml-auto truncate rounded border px-1.5 py-0.5 font-mono text-[10.5px]">
          {props.approval.branchPreview}
        </span>
      </div>
      <div class="flex items-start justify-between gap-3">
        <p class="text-muted-foreground line-clamp-2 min-w-0 flex-1 text-xs leading-relaxed">
          {props.approval.goal}
        </p>
        <button
          class={secondaryButtonClass}
          onClick={() => openPlanSpecTab("Proposal.md")}
          type="button"
        >
          Open Proposal.md
          <FiExternalLink aria-hidden="true" size={11} />
        </button>
      </div>
      <div class="border-border/70 flex flex-wrap items-center justify-between gap-2 border-t pt-2">
        <div class="text-muted-foreground flex flex-wrap items-center gap-1.5 text-[11px]">
          <BranchSelect
            disabled={busy()}
            onChange={(branch) => setProposalBaseBranch(props.planId, branch)}
            value={proposalBaseBranchFor(props.planId, props.approval.baseBranch)}
            workspaceId={props.planId}
          />
          <Show when={props.approval.harnessId}>{(harnessId) => <span>· {harnessId()}</span>}</Show>
        </div>
        <div class="flex items-center gap-1.5">
          <button
            class={secondaryButtonClass}
            disabled={busy()}
            onClick={() => void dismissMissionCreation(props.planId)}
            type="button"
          >
            <FiX aria-hidden="true" size={12} />
            Dismiss
          </button>
          <button
            class="border-primary bg-primary hover:not-disabled:bg-primary/90 inline-flex cursor-pointer items-center gap-1.5 rounded-md border px-2.5 py-1 text-xs font-medium text-white transition-colors disabled:cursor-not-allowed disabled:opacity-60"
            disabled={busy()}
            onClick={() => void approveMissionCreation(props.planId)}
            type="button"
          >
            Create Mission
            <kbd class="rounded bg-white/15 px-1 py-0.5 font-mono text-[10px] leading-none text-white/90">
              ⌘↵
            </kbd>
          </button>
        </div>
      </div>
    </section>
  );
};

const ApproveToBuildCard = (props: { readonly mission: Mission }) => {
  const approval = () =>
    props.mission.approval?.kind === "approve_build" ? props.mission.approval : null;
  const busy = () => isMissionActionPending(props.mission.id);

  return (
    <Show when={approval()}>
      {(gate) => (
        <section
          aria-label="Specification Ready"
          class="border-border bg-card flex flex-col gap-2.5 rounded-lg border px-3.5 py-3"
          data-testid="approve-to-build"
        >
          <div class="flex items-center gap-2">
            <span class="bg-primary/15 text-primary inline-flex h-5 w-5 shrink-0 items-center justify-center rounded">
              <FiFileText aria-hidden="true" size={12} />
            </span>
            <span class="text-foreground flex-1 text-xs font-semibold">Specification Ready</span>
            <WorkflowBadge workflow={props.mission.workflow} />
            <span class="border-border bg-secondary text-muted-foreground rounded border px-1.5 py-0.5 font-mono text-[10.5px]">
              {gate().branchName ?? props.mission.branch}
            </span>
          </div>
          <div class="flex items-start justify-between gap-3">
            <p class="text-muted-foreground line-clamp-2 min-w-0 flex-1 text-xs leading-relaxed">
              {gate().shortSummary ?? gate().specSummary}
            </p>
            <button
              class={secondaryButtonClass}
              onClick={() => openPlanSpecTab("Spec")}
              type="button"
            >
              Open Spec
              <FiExternalLink aria-hidden="true" size={11} />
            </button>
          </div>
          <div class="border-border/70 flex items-center justify-between gap-2 border-t pt-2">
            <button
              class={secondaryButtonClass}
              disabled={busy()}
              onClick={focusComposerInput}
              type="button"
            >
              <FiEdit2 aria-hidden="true" size={11} />
              Revise
            </button>
            <BuildModeSplitButton
              initialMode={untrack(() => gate().recommendedMode)}
              missionId={props.mission.id}
            />
          </div>
        </section>
      )}
    </Show>
  );
};

/**
 * Inline gate & feedback surface above the composer for both Plan proposals
 * (`ApproveMissionCard`) and Mission `specify` gates (`ApproveToBuildCard`),
 * plus inline conflict/error feedback when header merge actions fail.
 */
export const MissionActions = () => {
  const active = createMemo(() => activeWorkspace());
  const pendingPlanProposal = createMemo(() => {
    const approval = planApproval();
    return active().type === "plan" && approval?.kind === "approve_mission" ? approval : null;
  });
  const mission = createMemo(() => {
    const current = active();
    return current.type === "mission" ? current.mission : null;
  });
  const hasVisibleContent = createMemo(() => {
    if (pendingPlanProposal() !== null) {
      return true;
    }
    const currentMission = mission();
    if (currentMission !== null) {
      return (
        isOnboardingMission(currentMission) ||
        currentMission.approval?.kind === "approve_build" ||
        missionFeedbackFor(currentMission.id) !== undefined
      );
    }
    return missionFeedbackFor(planWorkspaceId()) !== undefined;
  });

  return (
    <Show when={hasVisibleContent()}>
      <div
        class="mx-auto flex w-full max-w-[720px] flex-col gap-2 px-6 pt-2"
        data-workspace-id={activeWorkspaceId()}
      >
        <Show when={pendingPlanProposal()}>
          {(proposal) => <ApproveMissionCard approval={proposal()} planId={planWorkspaceId()} />}
        </Show>
        <Show when={mission()}>
          {(current) => (
            <>
              <Show when={isOnboardingMission(current())}>
                <OnboardingMissionCard mission={current()} />
              </Show>
              <Show
                when={
                  !isOnboardingMission(current()) &&
                  current().approval?.kind === "approve_build"
                }
              >
                <ApproveToBuildCard mission={current()} />
              </Show>
              <MissionFeedbackBanner workspaceId={current().id} />
            </>
          )}
        </Show>
        <Show when={active().type === "plan"}>
          <MissionFeedbackBanner workspaceId={planWorkspaceId()} />
        </Show>
      </div>
    </Show>
  );
};
