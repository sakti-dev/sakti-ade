import { cleanup, Scroll, signal, Text, View, type JSX } from "nsh";
import type {
  BuildPreparation,
  BuildPreparationError,
  BuildPreview,
  WorktreePreparationStatus,
} from "~/contracts/build";
import { ActionButton } from "~/shared/ui/plan-controls";
import { InWindowPopover } from "~/shared/ui/InWindowPopover";
import { approveBuild, BuildIssue, getBuild, getPreview, retryBuild } from "./api";
import { consistentReview, sameBuild } from "./wire";

const reason: Record<BuildPreparationError, string> = {
  project_unavailable: "The registered checkout is unavailable.",
  base_changed: "The approved base could not be verified.",
  branch_taken: "The managed branch name is already in use.",
  path_taken: "The managed path is already in use.",
  git_failed: "Git could not prepare the worktree.",
  projection_failed: "The Host could not safely write the specification files.",
  host_interrupted: "The Host stopped during preparation.",
  worktree_changed: "The managed worktree has changed. Your files have been kept.",
};
const failures: Record<string, string> = {
  base_unavailable: "A reviewed base branch is unavailable. Restore it before refreshing.",
  project_unavailable:
    "A registered Project is unavailable. Restore its checkout before refreshing.",
  specification_not_approved:
    "Approve the current specification in Specify before preparing worktrees.",
  mission_not_found: "This Mission was not found.",
  store_unavailable: "The Host store is unavailable. Try again.",
  build_in_progress: "The Host is already preparing worktrees. Refresh to see progress.",
  build_approval_conflict: "Build authorization changed. Refresh to see the recorded Build.",
  worktree_conflict: "The Host found a worktree conflict. Refresh to inspect the existing Build.",
  request_id_conflict:
    "This request ID already belongs to a different operation. Refresh before acting again.",
  invalid_request: "The Host rejected this request.",
  request_too_large: "The review exceeds the Host’s request limit.",
  revision_exhausted: "The Host cannot allocate another revision.",
  build_not_found: "This Build was not found.",
};
const labels: Record<WorktreePreparationStatus, string> = {
  pending: "Waiting",
  creating: "Preparing",
  ready: "Ready",
  failed: "Failed",
  needs_attention: "Needs attention",
};
const titles: Record<BuildPreparation["status"], string> = {
  preparing: "Preparing worktrees",
  ready: "Worktrees ready",
  failed: "Preparation failed",
  interrupted: "Preparation interrupted",
};
type Operation =
  | { kind: "approve"; id: string; reviewed: BuildPreview }
  | { kind: "retry"; id: string; previous: BuildPreparation };
const retryable = (b: BuildPreparation) => b.status === "failed" || b.status === "interrupted";
function Review(props: { p: BuildPreview }) {
  return (
    <View class="gap-3">
      <Text class="text-base font-semibold text-foreground">
        {"Approved specification · revision " + props.p.specification.revision}
      </Text>
      <Text class="text-sm text-foreground">{props.p.specification.content.markdown}</Text>
      <Text class="text-sm font-medium text-foreground">Repository bases and appendices</Text>
      <Each of={props.p.projects} key={(p) => p.project_id}>
        {(p) => (
          <View class="gap-1 rounded-(--radius) border border-border p-3">
            <Text class="font-semibold text-foreground">{p().name}</Text>
            <Text class="text-xs text-muted-foreground">{p().project_id}</Text>
            <Text class="text-sm text-foreground">{p().base_branch}</Text>
            <Text class="text-sm text-foreground">{p().base_commit}</Text>
            <Text class="text-sm text-muted-foreground">
              {props.p.specification.content.projects.find((a) => a.project_id === p().project_id)
                ?.markdown ?? "No repository appendix."}
            </Text>
          </View>
        )}
      </Each>
      <Text class="text-sm text-muted-foreground">
        Approval pins this revision and these commits. It prepares worktrees and their specification
        files; it does not start Workers.
      </Text>
    </View>
  );
}
function Progress(props: {
  b: BuildPreparation;
  review: BuildPreview | null;
  compact?: boolean;
  projectName?: (id: string) => string;
}) {
  const technical = signal(false);
  return (
    <View class="gap-2">
      <If when={!props.compact}>
        <Text class="text-base font-semibold text-foreground">{titles[props.b.status]}</Text>
        <Text class="text-sm text-muted-foreground">
          {"Pinned specification · revision " + props.b.specification_revision}
        </Text>
        <Text class="text-xs text-muted-foreground">{"Build: " + props.b.build_id}</Text>
      </If>
      <If when={props.compact ? null : props.b.error_code}>
        {(code) => <Text class="text-sm text-destructive">{reason[code()]}</Text>}
      </If>
      <Each of={props.b.projects} key={(p) => p.project_id}>
        {(p) => (
          <View class="gap-1 rounded-(--radius) border border-border p-3">
            <Text class="text-sm font-semibold text-foreground">
              {props.review?.projects.find((r) => r.project_id === p().project_id)?.name ??
                props.projectName?.(p().project_id) ??
                p().project_id}
            </Text>
            <Text class="text-sm text-foreground">{labels[p().status]}</Text>
            <If when={!props.compact || technical()}>
              <Text class="text-xs text-muted-foreground">{p().base_branch}</Text>
              <Text class="text-xs text-muted-foreground">{p().base_commit}</Text>
              <Text class="text-xs text-muted-foreground">{p().branch}</Text>
              <If when={p().path}>
                {(path) => <Text class="text-xs text-muted-foreground">{path()}</Text>}
              </If>
            </If>
            <If when={p().error_code}>
              {(code) => <Text class="text-sm text-destructive">{reason[code()]}</Text>}
            </If>
            <If when={!props.compact && p().status === "needs_attention"}>
              <Text class="text-sm text-foreground">
                Inspect this worktree before retrying. Nothing will be reset or deleted here.
              </Text>
            </If>
          </View>
        )}
      </Each>
      <If when={props.compact}>
        <ActionButton
          variant="secondary"
          label={technical() ? "Hide technical details" : "Technical details"}
          onPress={() => technical.update((value) => !value)}
        />
      </If>
      <If when={props.b.status === "ready"}>
        <Text class="text-sm text-muted-foreground">
          The worktrees and specification files are ready.
        </Text>
      </If>
    </View>
  );
}

type Props = {
  missionId: string;
  buildId?: string;
  compact?: boolean;
  projectName?: (id: string) => string;
  readOnly?: boolean;
  onBuildRecorded?: () => void;
};

function BuildSession(props: Props) {
  const id = props.missionId,
    owner = new AbortController(),
    s = owner.signal;
  const build = signal<BuildPreparation | null>(null),
    reviewed = signal<BuildPreview | null>(null);
  const changed = signal<BuildPreview | null>(null),
    uncertain = signal<Operation | null>(null);
  const busy = signal(false),
    allowed = signal(false),
    notice = signal("Loading worktree status…");
  const open = signal(false);
  let timer: ReturnType<typeof setTimeout> | undefined,
    delay = 1000;
  const stop = () => {
    if (timer !== undefined) clearTimeout(timer);
    timer = undefined;
  };
  const schedule = () => {
    stop();
    if (s.aborted) return;
    if (!uncertain() && build()?.status === "preparing")
      timer = setTimeout(() => void load(), delay);
    else if (props.compact && build()?.status !== "ready")
      timer = setTimeout(() => void load(), Math.max(5000, delay));
  };
  cleanup(() => {
    stop();
    owner.abort();
  }); // Only end observation; never cancel Host work.
  function accept(next: BuildPreparation) {
    const previous = build();
    if (
      (props.buildId && next.build_id !== props.buildId) ||
      (previous && !sameBuild(previous, next))
    )
      throw new Error("Build pins changed");
    if (!retryable(next)) open.set(false);
    build.set(next);
    changed.set(null);
    allowed.set(true);
    if (!previous) props.onBuildRecorded?.();
  }
  async function load() {
    if (s.aborted || busy()) return;
    stop();
    busy.set(true);
    allowed.set(false);
    changed.set(null);
    try {
      const next = await getBuild(id, s);
      if (s.aborted) return;
      if (next) {
        accept(next);
        if (uncertain()?.kind === "approve" || !retryable(next)) uncertain.set(null);
      } else {
        if (build() || props.buildId) throw new Error("Recorded Build disappeared");
        if (!uncertain()) {
          const p = await getPreview(id, s);
          if (s.aborted) return;
          const old = reviewed();
          if (old && !consistentReview(old, p))
            throw new Error("Build review changed unexpectedly");
          reviewed.set(p);
          allowed.set(true);
        }
      }
      notice.set(
        uncertain() ? "Outcome not confirmed. Resend the same request to resolve it." : "",
      );
      delay = 1000;
    } catch (e) {
      if (s.aborted) return;
      notice.set(
        e instanceof BuildIssue
          ? (failures[e.code] ?? "Build data changed. Refresh to review.")
          : props.compact
            ? "Could not sync Build status. Retrying…"
            : "Cannot verify worktree status. Refresh to try again.",
      );
      delay = Math.min(8000, delay * 2);
    } finally {
      if (!s.aborted) {
        busy.set(false);
        schedule();
      }
    }
  }
  async function submit(op: Operation) {
    if (s.aborted || busy() || props.readOnly) return;
    stop();
    busy.set(true);
    allowed.set(false);
    notice.set(op.kind === "approve" ? "Sending approval…" : "Requesting preparation retry…");
    try {
      const b =
        op.kind === "approve"
          ? await approveBuild(op.reviewed, op.id, s)
          : await retryBuild(op.previous, op.id, s);
      if (s.aborted) return;
      accept(b);
      uncertain.set(null);
      notice.set("");
      delay = 1000;
    } catch (e) {
      if (s.aborted) return;
      if (!(e instanceof BuildIssue) || e.code === "store_unavailable") {
        uncertain.set(op);
        notice.set("Outcome not confirmed. Refresh status or resend the same request.");
      } else {
        uncertain.set(null);
        if (e.review) {
          changed.set(e.review);
          notice.set(
            "The reviewed bases or approval changed. Review the updated preview before approving.",
          );
        } else if (e.specification) {
          const rev = e.specification.current?.revision;
          notice.set(
            (rev
              ? "The current specification is revision " + rev + "."
              : "No current specification.") +
              (e.specification.approved_revision === rev && rev
                ? " Refresh for a new Build preview."
                : " Review and approve the current revision in Specify."),
          );
          reviewed.set(null);
        } else {
          notice.set(failures[e.code] ?? "Build data changed. Refresh before trying again.");
        }
      }
    } finally {
      if (!s.aborted) {
        busy.set(false);
        schedule();
      }
    }
  }
  function approve() {
    const p = reviewed();
    if (p && allowed() && !props.buildId && !build() && !uncertain() && !changed())
      void submit({ kind: "approve", id: crypto.randomUUID(), reviewed: p });
  }
  function retry() {
    const b = build();
    if (b && retryable(b) && allowed() && !uncertain())
      void submit({ kind: "retry", id: crypto.randomUUID(), previous: b });
  }
  void load();
  const details = () => (
    <View class="gap-3 border-t border-border bg-background p-4">
      <Text class="text-base font-semibold text-foreground">
        {props.compact ? "Build needs attention" : "Build worktrees"}
      </Text>
      <If
        when={build()}
        else={
          <View class="gap-2">
            <If when={props.readOnly || props.buildId ? null : reviewed()}>
              {(p) => (
                <View class="gap-2">
                  <Review p={p()} />
                  <ActionButton
                    label={"Approve Build for revision " + p().specification.revision}
                    disabled={busy() || !allowed() || !!uncertain() || !!changed()}
                    onPress={approve}
                  />
                </View>
              )}
            </If>
          </View>
        }
      >
        {(b) => (
          <View class="gap-2">
            <Progress
              b={b()}
              review={reviewed()}
              compact={props.compact}
              projectName={props.projectName}
            />
            <If when={!props.readOnly && retryable(b())}>
              <ActionButton
                label="Retry remaining worktrees"
                disabled={busy() || !allowed() || !!uncertain()}
                onPress={retry}
              />
            </If>
          </View>
        )}
      </If>
      <If when={!!notice()}>
        <Text class="text-sm text-muted-foreground">{notice()}</Text>
      </If>
      <If when={props.readOnly ? null : changed()}>
        {(p) => (
          <ActionButton
            label="Review updated preview"
            disabled={busy()}
            onPress={() => {
              if (busy()) return;
              reviewed.set(p());
              changed.set(null);
              allowed.set(true);
              notice.set("Review the revision, appendices and base commits before approving.");
            }}
          />
        )}
      </If>
      <If when={props.readOnly ? null : uncertain()}>
        {(op) => (
          <ActionButton
            label="Resend same request"
            disabled={busy()}
            onPress={() => void submit(op())}
          />
        )}
      </If>
      <If when={!props.compact}>
        <ActionButton
          label="Refresh worktree status"
          disabled={busy()}
          onPress={() => void load()}
        />
      </If>
    </View>
  );
  return props.compact ? (
    <If when={retryableStatus()}>
      <InWindowPopover
        open={open()}
        onOpenChange={open.set}
        label="Build needs attention"
        triggerClass="min-h-7 items-center justify-center rounded-md border border-border bg-card px-2 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
        trigger={<Text class="text-xs text-destructive">Build needs attention</Text>}
        width={380}
        align="end"
        side="below"
      >
        <Scroll class="max-h-96">{details()}</Scroll>
      </InWindowPopover>
    </If>
  ) : (
    <If when={!props.onBuildRecorded || !build()}>{details()}</If>
  );

  function retryableStatus() {
    const current = build();
    return current !== null && retryable(current);
  }
}
export function BuildPanel(props: Props): JSX.Element {
  return (
    <Each of={[props.missionId]} key={(id) => id}>
      {(id) => (
        <BuildSession
          missionId={id()}
          buildId={props.buildId}
          compact={props.compact}
          projectName={props.projectName}
          readOnly={props.readOnly}
          onBuildRecorded={props.onBuildRecorded}
        />
      )}
    </Each>
  );
}
