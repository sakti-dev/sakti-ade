import type {
  ApproveMissionGateDto,
  MissionWorkflow,
} from "@sakti-code/server";
import {
  FiAlertTriangle,
  FiCheck,
  FiExternalLink,
  FiFileText,
  FiGitBranch,
  FiGitMerge,
  FiTerminal,
  FiX,
} from "solid-icons/fi";
import { createMemo, createSignal, Show, untrack } from "solid-js";

import { openPlanSpecTab } from "~/domains/tabs/stores/tabs-store";
import { cn } from "~/shared/lib/cn";

import {
  activeWorkspace,
  activeWorkspaceId,
  approveMissionCreation,
  completeMissionMerge,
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
import { MarkDoneConfirmDialog } from "./mark-done-confirm-dialog";

const secondaryButtonClass = cn(
  "border-border text-muted-foreground hover:bg-accent hover:text-foreground inline-flex cursor-pointer items-center gap-1.5 rounded-md border px-2.5 py-1 text-xs font-medium transition-colors disabled:cursor-not-allowed disabled:opacity-60"
);

const WorkflowBadge = (props: {
  readonly workflow?: MissionWorkflow | undefined;
}) => {
  const value = () => props.workflow ?? "full";
  return (
    <span
      class={cn(
        "rounded border px-1.5 py-0.5 text-[10px] font-medium tracking-wide uppercase",
        value() === "hotfix"
          ? "border-amber-500/40 bg-amber-500/10 text-amber-300"
          : "border-border bg-secondary text-muted-foreground"
      )}
      data-testid="mission-workflow-badge"
    >
      {value()}
    </span>
  );
};

const isOnboardingMission = (mission: Mission): boolean =>
  mission.workflow === "onboarding" || mission.phase === "onboarding";

/**
 * A pending gate that can be anchored in the chat timeline to the tool call
 * that staged it (e.g. `create_mission` → `approve_mission`).
 */
export interface PendingGateAnchor {
  /** Bare tool name that staged the gate (suffix-matched against `a.b` names). */
  readonly toolName: string;
  /** Workspace (session) the gate belongs to. */
  readonly workspaceId: string;
}

/**
 * The pending gate whose card can be anchored mid-timeline, or `null` when the
 * currently visible cards are not gate-triggered (in-review, feedback) or no
 * gate is pending.
 */
export const pendingGateAnchor = (): PendingGateAnchor | null => {
  const current = activeWorkspace();
  if (current.type === "plan") {
    const approval = planApproval();
    return approval?.kind === "approve_mission"
      ? { toolName: "create_mission", workspaceId: planWorkspaceId() }
      : null;
  }
  if (current.type === "mission") {
    const kind = current.mission.approval?.kind;
    return kind === "approve_build" || kind === "approve_onboarding"
      ? { toolName: "transition_mission", workspaceId: current.mission.id }
      : null;
  }
  return null;
};

/** Whether any MissionActions card/banner is currently visible. */
export const missionActionsVisible = (): boolean => {
  const current = activeWorkspace();
  if (current.type === "plan") {
    if (planApproval()?.kind === "approve_mission") {
      return true;
    }
  } else if (current.type === "mission") {
    const m = current.mission;
    if (
      (isOnboardingMission(m) && m.approval?.kind === "approve_onboarding") ||
      m.approval?.kind === "approve_build" ||
      (!isOnboardingMission(m) && m.status === "in_review")
    ) {
      return true;
    }
  }
  return missionFeedbackFor(planWorkspaceId()) !== undefined;
};

/**
 * Confirmation card shown above the composer once an Onboarding Mission calls
 * `transition_mission({ to: "done" })` and stages `approve_onboarding`.
 */
const OnboardingMissionCard = (props: { readonly mission: Mission }) => {
  const busy = () => isMissionActionPending(props.mission.id);
  const pendingApproval = () =>
    props.mission.approval?.kind === "approve_onboarding"
      ? props.mission.approval
      : null;
  const [commitMessage, setCommitMessage] = createSignal("");
  const effectiveCommitMessage = () =>
    commitMessage().trim() ||
    pendingApproval()?.commitMessage ||
    "chore: configure project onboarding";

  return (
    <Show when={pendingApproval()}>
      {(gate) => (
        <section
          aria-label="Onboarding Ready"
          class="border-border bg-card flex flex-col gap-2.5 rounded-lg border px-3.5 py-3"
          data-testid="onboarding-mission"
        >
          <div class="flex items-center gap-2">
            <span class="bg-primary/15 text-primary inline-flex h-5 w-5 shrink-0 items-center justify-center rounded">
              <FiTerminal aria-hidden="true" size={12} />
            </span>
            <span class="text-foreground min-w-0 truncate text-xs font-semibold">
              Onboarding Ready
            </span>
            <span class="text-muted-foreground text-[11px]">
              Workspace setup
            </span>
            <span class="border-border bg-secondary text-muted-foreground ml-auto rounded border px-1.5 py-0.5 font-mono text-[10.5px]">
              onboarding
            </span>
          </div>
          <div class="flex items-start justify-between gap-3">
            <p class="text-muted-foreground line-clamp-2 min-w-0 flex-1 text-xs leading-relaxed">
              {gate().summary ||
                props.mission.goal ||
                "Set up git, AGENTS.md, .agents/scripts.json, and workflow skill preferences."}
            </p>
            <Show when={gate().summary || props.mission.specSummary}>
              <button
                class={secondaryButtonClass}
                onClick={() => openPlanSpecTab("Spec")}
                type="button"
              >
                Open Summary
                <FiExternalLink aria-hidden="true" size={11} />
              </button>
            </Show>
          </div>
          <div class="flex items-center gap-2">
            <label
              class="text-muted-foreground shrink-0 text-[11px]"
              for="onboarding-commit-msg"
            >
              Commit
            </label>
            <input
              class="border-border bg-background text-foreground placeholder:text-muted-foreground focus:border-ring min-w-0 flex-1 rounded border px-2 py-1 font-mono text-[11px] focus:outline-none"
              id="onboarding-commit-msg"
              onInput={(event) => setCommitMessage(event.currentTarget.value)}
              placeholder={
                gate().commitMessage ?? "chore: configure project onboarding"
              }
              type="text"
              value={commitMessage()}
            />
          </div>
          <div class="border-border/70 flex flex-wrap items-center justify-between gap-2 border-t pt-2">
            <span class="text-muted-foreground text-[11px]">
              Review setup and choose whether to commit
            </span>
            <div class="flex items-center gap-1.5">
              <button
                class={secondaryButtonClass}
                data-testid="onboarding-dismiss"
                disabled={busy()}
                onClick={() => void dismissMissionCreation(props.mission.id)}
                type="button"
              >
                <FiX aria-hidden="true" size={12} />
                Dismiss
              </button>
              <button
                class={secondaryButtonClass}
                data-testid="onboarding-complete-only"
                disabled={busy()}
                onClick={() =>
                  void markMissionDone(props.mission.id, { commit: false })
                }
                type="button"
              >
                Complete Only
              </button>
              <button
                class="border-primary bg-primary hover:not-disabled:bg-primary/90 inline-flex cursor-pointer items-center gap-1.5 rounded-md border px-2.5 py-1 text-xs font-medium text-white transition-colors disabled:cursor-not-allowed disabled:opacity-60"
                data-testid="onboarding-confirm-done"
                disabled={busy()}
                onClick={() =>
                  void markMissionDone(props.mission.id, {
                    commit: true,
                    commitMessage: effectiveCommitMessage(),
                  })
                }
                type="button"
              >
                <FiCheck aria-hidden="true" size={12} />
                Commit &amp; Complete
              </button>
            </div>
          </div>
        </section>
      )}
    </Show>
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
              : "border-destructive/40 bg-destructive/10 text-destructive"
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
            value={proposalBaseBranchFor(
              props.planId,
              props.approval.baseBranch
            )}
            workspaceId={props.planId}
          />
          <Show when={props.approval.harnessId}>
            {(harnessId) => <span>· {harnessId()}</span>}
          </Show>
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
    props.mission.approval?.kind === "approve_build"
      ? props.mission.approval
      : null;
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
            <span class="text-foreground flex-1 text-xs font-semibold">
              Specification Ready
            </span>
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
              data-testid="approve-build-dismiss"
              disabled={busy()}
              onClick={() => void dismissMissionCreation(props.mission.id)}
              type="button"
            >
              <FiX aria-hidden="true" size={12} />
              Dismiss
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
 * Inline post-review card above the composer when a Mission reaches
 * `in_review`, mirroring the Plan → Mission and Specify → Build cards with
 * direct `Complete & Merge`, `Mark Done`, and `Dismiss` actions.
 */
const ReviewReadyCard = (props: { readonly mission: Mission }) => {
  const busy = () => isMissionActionPending(props.mission.id);
  const [confirmMarkDoneOpen, setConfirmMarkDoneOpen] = createSignal(false);

  return (
    <section
      aria-label="Ready for Review"
      class="border-border bg-card flex flex-col gap-2.5 rounded-lg border px-3.5 py-3"
      data-testid="review-ready"
    >
      <div class="flex items-center gap-2">
        <span class="bg-primary/15 text-primary inline-flex h-5 w-5 shrink-0 items-center justify-center rounded">
          <FiGitMerge aria-hidden="true" size={12} />
        </span>
        <span class="text-foreground flex-1 text-xs font-semibold">
          Ready for Review
        </span>
        <WorkflowBadge workflow={props.mission.workflow} />
        <Show when={props.mission.branch}>
          {(branch) => (
            <span class="border-border bg-secondary text-muted-foreground rounded border px-1.5 py-0.5 font-mono text-[10.5px]">
              {branch()}
            </span>
          )}
        </Show>
      </div>
      <div class="flex items-start justify-between gap-3">
        <p class="text-muted-foreground line-clamp-2 min-w-0 flex-1 text-xs leading-relaxed">
          {props.mission.goal ??
            "Review the branch changes and choose how to finish this Mission."}
        </p>
        <Show when={props.mission.specSummary}>
          <button
            class={secondaryButtonClass}
            onClick={() => openPlanSpecTab("Spec")}
            type="button"
          >
            Open Spec
            <FiExternalLink aria-hidden="true" size={11} />
          </button>
        </Show>
      </div>
      <div class="border-border/70 flex flex-wrap items-center justify-between gap-2 border-t pt-2">
        <div class="flex items-center gap-1.5">
          <button
            class={secondaryButtonClass}
            data-testid="review-dismiss"
            disabled={busy()}
            onClick={() => void dismissMissionCreation(props.mission.id)}
            type="button"
          >
            <FiX aria-hidden="true" size={12} />
            Dismiss
          </button>
          <button
            class={secondaryButtonClass}
            data-testid="review-mark-done"
            disabled={busy()}
            onClick={() => setConfirmMarkDoneOpen(true)}
            type="button"
          >
            <FiCheck aria-hidden="true" size={11} />
            Mark Done
          </button>
        </div>
        <button
          class="border-primary bg-primary hover:not-disabled:bg-primary/90 inline-flex cursor-pointer items-center gap-1.5 rounded-md border px-2.5 py-1 text-xs font-medium text-white transition-colors disabled:cursor-not-allowed disabled:opacity-60"
          data-testid="review-complete-merge"
          disabled={busy()}
          onClick={() => void completeMissionMerge(props.mission.id)}
          type="button"
        >
          <FiGitMerge aria-hidden="true" size={12} />
          Complete &amp; Merge
        </button>
      </div>
      <MarkDoneConfirmDialog
        branch={props.mission.branch}
        busy={busy()}
        onConfirm={() => void markMissionDone(props.mission.id)}
        onOpenChange={setConfirmMarkDoneOpen}
        open={confirmMarkDoneOpen()}
      />
    </section>
  );
};

/**
 * Inline gate & feedback surface above the composer for Plan proposals
 * (`ApproveMissionCard`), Mission `specify` gates (`ApproveToBuildCard`),
 * `in_review` Missions (`ReviewReadyCard`), and `onboarding` Missions, plus
 * inline conflict/error feedback when merge actions fail.
 */
export const MissionActions = () => {
  const active = createMemo(() => activeWorkspace());
  const pendingPlanProposal = createMemo(() => {
    const approval = planApproval();
    return active().type === "plan" && approval?.kind === "approve_mission"
      ? approval
      : null;
  });
  const mission = createMemo(() => {
    const current = active();
    return current.type === "mission" ? current.mission : null;
  });
  const hasVisibleContent = createMemo(() => missionActionsVisible());

  return (
    <Show when={hasVisibleContent()}>
      <div
        class="mx-auto flex w-full max-w-[720px] flex-col gap-2 pt-2"
        data-workspace-id={activeWorkspaceId()}
      >
        <Show when={pendingPlanProposal()}>
          {(proposal) => (
            <ApproveMissionCard
              approval={proposal()}
              planId={planWorkspaceId()}
            />
          )}
        </Show>
        <Show when={mission()}>
          {(current) => (
            <>
              <Show
                when={
                  isOnboardingMission(current()) &&
                  current().approval?.kind === "approve_onboarding"
                }
              >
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
              <Show
                when={
                  !isOnboardingMission(current()) &&
                  current().status === "in_review"
                }
              >
                <ReviewReadyCard mission={current()} />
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
