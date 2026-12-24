import { cleanup, effect, Scroll, signal, Text, untracked, View, type JSX } from "nsh";
import { Button } from "nsh/base";
import type {
  BuildPreparation,
  BuildPreparationError,
  BuildPreview,
  WorktreePreparationStatus,
} from "~/contracts/build";
import { ActionButton } from "~/shared/ui/plan-controls";
import { DisclosureChevron } from "~/shared/ui/DisclosureChevron";
import { TransitionCard } from "~/domains/chat/components/TransitionCard";
import { ChatMarkdown } from "~/domains/chat/components/ChatMarkdown";
import type { ChatDocument } from "~/domains/chat/components/ExploreRunTabs";
import { references } from "../specify/api";
import { useSpecificationReferences } from "../specify/references";
import { SpecificationCard } from "../specify/SpecificationDocuments";
import { approveBuild, BuildIssue, getBuild, getPreview } from "./api";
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
type ApprovalRequest = { id: string; reviewed: BuildPreview };
const retryable = (b: BuildPreparation) => b.status === "failed" || b.status === "interrupted";
function Review(props: { p: BuildPreview; documentTab?: boolean }) {
  return (
    <View class="gap-3">
      <If when={!props.documentTab}>
        <Text class="text-base font-semibold text-foreground">
          {"Approved specification · revision " + props.p.specification.revision}
        </Text>
        <Text class="text-sm text-foreground">{props.p.specification.content.markdown}</Text>
      </If>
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
  recoveryAction?: JSX.Element;
}) {
  const technical = signal(false);
  const blocked = (status: WorktreePreparationStatus) =>
    status === "failed" || status === "needs_attention";
  const projects = () =>
    props.compact
      ? [...props.b.projects].sort((a, b) => Number(blocked(b.status)) - Number(blocked(a.status)))
      : props.b.projects;
  return (
    <View class={props.compact ? "gap-1" : "gap-2"}>
      <If when={!props.compact}>
        <Text class="text-base font-semibold text-foreground">{titles[props.b.status]}</Text>
        <Text class="text-sm text-muted-foreground">
          {"Pinned specification · revision " + props.b.specification_revision}
        </Text>
        <Text class="text-xs text-muted-foreground">{"Build: " + props.b.build_id}</Text>
      </If>
      <If
        when={
          props.compact &&
          props.b.projects.some((project) => project.error_code === props.b.error_code)
            ? null
            : props.b.error_code
        }
      >
        {(code) => (
          <Text class={props.compact ? "text-sm text-foreground" : "text-sm text-destructive"}>
            {reason[code()]}
          </Text>
        )}
      </If>
      <Each of={projects()} key={(p) => p.project_id}>
        {(p) => (
          <View
            class={
              props.compact
                ? "min-w-0 gap-0.5 py-1.5"
                : "gap-1 rounded-(--radius) border border-border p-3"
            }
          >
            <View
              class={
                props.compact
                  ? "min-w-0 flex-row flex-wrap items-baseline justify-between gap-x-3"
                  : "gap-1"
              }
            >
              <Text class="min-w-0 shrink text-sm font-semibold text-foreground">
                {props.review?.projects.find((r) => r.project_id === p().project_id)?.name ??
                  props.projectName?.(p().project_id) ??
                  p().project_id}
              </Text>
              <Text
                class={
                  props.compact
                    ? "shrink-0 text-xs " +
                      (blocked(p().status)
                        ? "font-medium text-destructive"
                        : "text-muted-foreground")
                    : "text-sm text-foreground"
                }
              >
                {labels[p().status]}
              </Text>
            </View>
            <If when={props.compact ? p().error_code : null}>
              {(code) => <Text class="text-xs text-muted-foreground">{reason[code()]}</Text>}
            </If>
            <If when={!props.compact || technical()}>
              <View class={props.compact ? "mt-1 gap-0.5 border-l border-border pl-2" : "gap-1"}>
                <Text class="text-xs text-muted-foreground">{p().base_branch}</Text>
                <Text class="font-mono text-xs text-muted-foreground">{p().base_commit}</Text>
                <Text class="text-xs text-muted-foreground">{p().branch}</Text>
                <If when={p().path}>
                  {(path) => <Text class="text-xs text-muted-foreground">{path()}</Text>}
                </If>
              </View>
            </If>
            <If when={props.compact ? null : p().error_code}>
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
        <View class="mt-1 flex-row flex-wrap items-center justify-between gap-2 border-t border-border pt-2">
          <Button
            accessibilityLabel={technical() ? "Hide technical details" : "Technical details"}
            expanded={technical()}
            class="min-h-7 flex-row items-center gap-1 rounded-md px-1.5 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
            onPress={() => technical.update((value) => !value)}
          >
            <DisclosureChevron expanded={technical()} />
            <Text class="text-xs font-medium text-muted-foreground">Technical details</Text>
          </Button>
          {props.recoveryAction}
        </View>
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
  onOpenDocument?: (document: ChatDocument) => void;
  onAskLeader?: (build: string, message: string) => void;
  canAskLeader?: () => boolean;
};

function BuildSession(props: Props) {
  const id = props.missionId,
    owner = new AbortController(),
    s = owner.signal;
  const build = signal<BuildPreparation | null>(null),
    reviewed = signal<BuildPreview | null>(null);
  const changed = signal<BuildPreview | null>(null),
    uncertain = signal<ApprovalRequest | null>(null);
  const files = useSpecificationReferences(references, s);
  effect(() => {
    const preview = reviewed();
    if (preview && props.onOpenDocument) {
      untracked(() => void files.load(preview, preview.specification.revision));
    }
  });
  const busy = signal(false),
    allowed = signal(false),
    notice = signal("Loading worktree status…");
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
        uncertain.set(null);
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
  async function submit(op: ApprovalRequest) {
    if (s.aborted || busy() || props.readOnly) return;
    stop();
    busy.set(true);
    allowed.set(false);
    notice.set("Sending approval…");
    try {
      const b = await approveBuild(op.reviewed, op.id, s);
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
      void submit({ id: crypto.randomUUID(), reviewed: p });
  }
  void load();
  function openSpecification(preview: BuildPreview) {
    const { revision, content } = preview.specification;
    props.onOpenDocument?.({
      id: "build-review-specification:" + preview.mission_id + ":" + revision,
      title: "Specification · revision " + revision,
      description: "Specification · revision " + revision,
      render: () => (
        <Scroll class="min-h-0 flex-1">
          <View class="w-full max-w-[890px] self-center gap-3 p-4">
            <Text class="text-sm font-semibold text-foreground">
              {"Specification · revision " + revision}
            </Text>
            <ChatMarkdown markdown={content.markdown} streaming={false} />
          </View>
        </Scroll>
      ),
    });
  }
  const approveAction = (revision: number) => (
    <ActionButton
      label={"Approve Build for revision " + revision}
      size="compact"
      disabled={busy() || !allowed() || !!uncertain() || !!changed()}
      onPress={approve}
    />
  );
  const recoveryAction = () => (
    <If when={!props.readOnly && retryableStatus()}>
      <If when={props.onAskLeader}>
        {(ask) => (
          <ActionButton
            label="Diagnose with Leader"
            size="compact"
            disabled={busy() || !!uncertain() || !props.canAskLeader?.()}
            onPress={() => {
              const current = build();
              if (!current || !retryable(current)) return;
              const failures = current.projects.flatMap((project) =>
                project.error_code
                  ? [
                      (props.projectName?.(project.project_id) ?? project.project_id) +
                        " — " +
                        reason[project.error_code],
                    ]
                  : [],
              );
              if (!failures.length && current.error_code) failures.push(reason[current.error_code]);
              ask()(
                current.build_id,
                [
                  "Diagnose what is blocking Build preparation. If preparation can succeed now, use the Build recovery tool to retry it. Otherwise, explain what I need to fix before asking you again.",
                  ...failures.map((failure) => "- " + failure),
                ].join("\n"),
              );
            }}
          />
        )}
      </If>
    </If>
  );
  const details = () => (
    <View class={props.compact ? "gap-2" : "gap-3 border-t border-border bg-background p-4"}>
      <If when={!props.compact}>
        <Text class="text-base font-semibold text-foreground">Build worktrees</Text>
      </If>
      <If
        when={build()}
        else={
          <View class="gap-2">
            <If when={props.readOnly || props.buildId ? null : reviewed()}>
              {(p) => (
                <View class="gap-2">
                  <If when={props.onOpenDocument}>
                    <SpecificationCard
                      title="Approve specification for Build"
                      headerAction={approveAction(p().specification.revision)}
                      testID="build-review-specification-files"
                      revision={p().specification.revision}
                      scope={p()}
                      references={
                        files.state()?.revision === p().specification.revision
                          ? files.state()?.items
                          : undefined
                      }
                      failed={
                        files.state()?.revision === p().specification.revision &&
                        !!files.state()?.failed
                      }
                      onOpenDocument={props.onOpenDocument}
                      onOpenSpecification={() => openSpecification(p())}
                      onRetry={() => void files.load(p(), p().specification.revision)}
                    />
                  </If>
                  <Review p={p()} documentTab={!!props.onOpenDocument} />
                  <If when={!props.onOpenDocument}>{approveAction(p().specification.revision)}</If>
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
              recoveryAction={props.compact ? recoveryAction() : undefined}
            />
            <If when={!props.compact}>{recoveryAction()}</If>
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
      <TransitionCard
        title={
          build()?.status === "interrupted"
            ? "Build preparation interrupted"
            : "Build preparation failed"
        }
        marker="!"
      >
        {details()}
      </TransitionCard>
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
          onOpenDocument={props.onOpenDocument}
          onAskLeader={props.onAskLeader}
          canAskLeader={props.canAskLeader}
        />
      )}
    </Each>
  );
}
