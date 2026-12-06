import {
  FiAlertTriangle,
  FiArchive,
  FiCheckCircle,
  FiGitMerge,
  FiPlay,
} from "solid-icons/fi";
import { createMemo, Show } from "solid-js";

import { cn } from "~/shared/lib/cn";

import {
  activeWorkspace,
  activeWorkspaceId,
  approveMissionBuild,
  archiveMissionOnServer,
  completeMissionMerge,
  isMissionActionPending,
  markMissionDone,
  missionFeedbackFor,
} from "../stores/workspace-store";
import type { Mission } from "../stores/workspace-store";

/**
 * Inline Mission lifecycle controls in **Chat**: the **Approve to Build** gate
 * after `specify`, and **Complete & Merge** / **Mark Done** / **Archive** for
 * an **In Review** Mission, with conflict feedback kept next to the actions.
 */

const actionButtonClass = cn(
  "inline-flex cursor-pointer items-center gap-1.5 rounded-md border px-2.5 py-1 text-xs font-medium transition-colors"
);

const ApproveToBuildCard = (props: { mission: Mission }) => {
  const approval = () => props.mission.approval;
  const busy = () => isMissionActionPending(props.mission.id);

  return (
    <Show when={approval()}>
      {(gate) => (
        <section
          aria-label="Approve to Build"
          class="border-primary/40 bg-primary/10 flex flex-col gap-2 rounded-lg border px-3 py-2.5"
          data-testid="approve-to-build"
        >
          <div class="flex items-center gap-2">
            <span class="text-primary inline-flex shrink-0">
              <FiCheckCircle aria-hidden="true" size={15} />
            </span>
            <span class="text-foreground flex-1 text-xs font-semibold">
              Approve to Build
            </span>
            <span class="text-muted-foreground font-mono text-[10.5px]">
              {gate().branchName ?? props.mission.branch}
            </span>
          </div>
          <p class="text-muted-foreground max-h-40 overflow-y-auto text-xs leading-relaxed whitespace-pre-wrap">
            {gate().specSummary}
          </p>
          <div class="flex items-center gap-1.5">
            <button
              class={cn(
                actionButtonClass,
                "border-primary bg-primary hover:not-disabled:bg-primary/90 text-white disabled:opacity-60"
              )}
              disabled={busy()}
              onClick={() => void approveMissionBuild(props.mission.id)}
              type="button"
            >
              <FiPlay aria-hidden="true" size={12} />
              Approve to Build
            </button>
          </div>
        </section>
      )}
    </Show>
  );
};

const InReviewActions = (props: { mission: Mission }) => {
  const busy = () => isMissionActionPending(props.mission.id);
  const feedback = () => missionFeedbackFor(props.mission.id);

  return (
    <section
      aria-label="Mission review actions"
      class="border-border bg-card flex flex-col gap-2 rounded-lg border px-3 py-2.5"
      data-testid="mission-review-actions"
    >
      <div class="flex items-center gap-2">
        <span class="text-primary inline-flex shrink-0">
          <FiGitMerge aria-hidden="true" size={15} />
        </span>
        <span class="text-foreground flex-1 text-xs font-semibold">
          In Review
        </span>
        <span class="text-muted-foreground font-mono text-[10.5px]">
          {props.mission.branch}
        </span>
      </div>
      <div class="flex flex-wrap items-center gap-1.5">
        <button
          class={cn(
            actionButtonClass,
            "border-primary bg-primary hover:not-disabled:bg-primary/90 text-white disabled:opacity-60"
          )}
          disabled={busy()}
          onClick={() => void completeMissionMerge(props.mission.id)}
          type="button"
        >
          Complete &amp; Merge
        </button>
        <button
          class={cn(
            actionButtonClass,
            "border-border text-foreground hover:bg-accent disabled:opacity-60"
          )}
          disabled={busy()}
          onClick={() => void markMissionDone(props.mission.id)}
          type="button"
        >
          Mark Done
        </button>
        <button
          class={cn(
            actionButtonClass,
            "border-border text-muted-foreground hover:bg-accent hover:text-foreground disabled:opacity-60"
          )}
          disabled={busy()}
          onClick={() => void archiveMissionOnServer(props.mission.id)}
          type="button"
        >
          <FiArchive aria-hidden="true" size={12} />
          Archive
        </button>
      </div>
      <Show when={feedback()}>
        {(entry) => (
          <p
            class={cn(
              "flex items-start gap-1.5 rounded-md border px-2 py-1.5 text-[11.5px] leading-relaxed",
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
    </section>
  );
};

/** Done Missions keep Archive available (worktree or transcript cleanup). */
const DoneActions = (props: { mission: Mission }) => {
  const busy = () => isMissionActionPending(props.mission.id);
  return (
    <section
      aria-label="Mission done actions"
      class="border-border bg-card flex items-center gap-2 rounded-lg border px-3 py-2"
      data-testid="mission-done-actions"
    >
      <span class="text-success inline-flex shrink-0">
        <FiCheckCircle aria-hidden="true" size={15} />
      </span>
      <span class="text-foreground flex-1 text-xs font-semibold">Done</span>
      <button
        class={cn(
          actionButtonClass,
          "border-border text-muted-foreground hover:bg-accent hover:text-foreground disabled:opacity-60"
        )}
        disabled={busy()}
        onClick={() => void archiveMissionOnServer(props.mission.id)}
        type="button"
      >
        <FiArchive aria-hidden="true" size={12} />
        Archive
      </button>
    </section>
  );
};

export const MissionActions = () => {
  const mission = createMemo(() => {
    const active = activeWorkspace();
    return active.type === "mission" ? active.mission : null;
  });

  return (
    <Show when={mission()}>
      {(current) => (
        <div
          class="mx-auto flex w-full max-w-[720px] flex-col gap-2 px-6 pt-2"
          data-workspace-id={activeWorkspaceId()}
        >
          <Show when={current().approval !== null}>
            <ApproveToBuildCard mission={current()} />
          </Show>
          <Show when={current().status === "in_review"}>
            <InReviewActions mission={current()} />
          </Show>
          <Show when={current().status === "done"}>
            <DoneActions mission={current()} />
          </Show>
        </div>
      )}
    </Show>
  );
};
