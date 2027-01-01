import { cleanup, effect, Scroll, signal, Text, untracked, View, type JSX } from "nsh";
import { Input } from "nsh/base";
import type { ExploreRun } from "~/contracts/chat";
import type { ChatDocument } from "~/domains/chat/components/ExploreRunTabs";
import {
  SpecificationCard,
  SpecificationDocuments,
  VerificationCheckDocument,
} from "./SpecificationDocuments";
import { useSpecificationReferences } from "./references";
import type {
  MissionSpecification,
  MissionTurn,
  SpecificationContent,
  SpecificationRevision,
  SubmitMissionTurn,
} from "~/contracts/specify";
import { ChatComposer } from "~/domains/chat/components/ChatComposer";
import type { PermissionControl } from "~/domains/chat/permission-control";
import { SpecifyConversation, type ConversationTurn } from "./SpecifyConversation";
import type { Mission } from "../wire";
import { useModelPicker } from "~/domains/agents/useModelPicker";
import { ComposerModelPicker } from "~/domains/agents/ComposerModelPicker";
import { MissionProjectsPopover } from "~/domains/project/ProjectsPopover";
import { bytes, nonblank, sameSelection } from "../wire";
import { draftKey, readDraft, saveDraft } from "./leaderDraft";
import { ActionButton } from "~/shared/ui/plan-controls";
import { ChangesCard } from "~/domains/repository/changes/ChangesCard";
import { textChanges } from "~/domains/repository/changes/text-changes";
import { OrchestrationPlan } from "../orchestration/OrchestrationPlan";
import {
  modeLabel,
  sameSubmission,
  type Mode,
  type OrchestrationSubmission,
} from "../orchestration/wire";
import * as orchestration from "../orchestration/api";
import { approveBuild, BuildIssue, getPreview } from "../build/api";
import * as api from "./api";
import {
  active,
  isContent,
  KiB,
  sameContent,
  sameRevision,
  type ConversationSnapshot,
  type Scope,
} from "./wire";

type Props = {
  missionId: string;
  readOnly: boolean;
  phaseUnavailable?: boolean;
  onPhaseConflict?: () => void;
  showLeaderComposer?: boolean;
  mission?: Mission | null;
  permission?: PermissionControl;
  retryLeader?: () => void;
  retryUncertain?: boolean;
  retryBusy?: boolean;
  canLoadConversation?: boolean;
  onBuildReviewAvailable?: (available: boolean) => void;
  onReviewBuild?: () => void;
  buildActivity?: (
    ask: (build: string, text: string) => void,
    canAsk: () => boolean,
  ) => JSX.Element;
  reviewActivity?: JSX.Element;
  showSpecification?: boolean;
  onOpenSpecification?: () => void;
  onOpenExplore?: (run: () => ExploreRun) => void;
  onOpenDocument?: (document: ChatDocument) => void;
};
type Job = {
  label: string;
  kind: "spec" | "message" | "cancel";
  perform: () => Promise<() => void>;
};
const blank = (): SpecificationContent => ({ markdown: "", projects: [] });
const buildFailure: Record<string, string> = {
  base_changed: "Repository bases changed while approving. Approve again to pin the new tips.",
  specification_not_approved: "Approve the current specification revision before starting Build.",
  build_in_progress: "Build is already preparing worktrees.",
  build_approval_conflict: "Build authorization changed. Refresh before approving again.",
  worktree_conflict: "Build authorization changed. Refresh before approving again.",
  orchestration_selection_required: "This plan was replaced. Refresh to review the current plan.",
  orchestration_selection_stale: "This plan was replaced. Refresh to review the current plan.",
  contract_freeze_check_required:
    "Max Parallel needs an approved verification script for Contract Freeze.",
  contract_freeze_check_unavailable:
    "The Contract Freeze script is unavailable at the Mission base.",
  contract_freeze_check_snapshot_missing:
    "The verification script needs to be captured for review.",
  contract_freeze_check_snapshot_stale: "The verification script changed since it was captured.",
  contract_freeze_single_project_required: "Max Parallel verification requires a single Project.",
  sequential_requires_single_project:
    "Sequential needs one Project. Choose a parallel mode for this Mission.",
  orchestration_not_installed: "This plan was replaced. Refresh to review the current plan.",
  project_unavailable:
    "A Project checkout or base branch is unavailable. Restore it before starting Build.",
  base_unavailable:
    "A Project checkout or base branch is unavailable. Restore it before starting Build.",
};

function MarkdownField(p: {
  label: string;
  value: string;
  disabled: boolean;
  change: (v: string) => void;
}) {
  return (
    <View class="gap-1">
      <Text class="text-xs font-medium text-muted-foreground">{p.label}</Text>
      <Input
        accessibilityLabel={p.label}
        multiline
        value={p.value}
        disabled={p.disabled}
        class="min-h-24 rounded-(--radius) border border-input bg-background px-3 py-2 text-sm text-foreground focus-visible:ring-2 focus-visible:ring-ring"
        onChange={({ value }) => p.change(value)}
      />
    </View>
  );
}
function RevisionText(p: { value: SpecificationRevision; scope: Scope }) {
  return (
    <View class="gap-2 border-l border-border pl-3">
      <Text class="text-sm font-semibold text-foreground">
        {"Revision " + p.value.revision + " · " + p.value.origin}
      </Text>
      <Text class="text-sm text-foreground">{p.value.content.markdown}</Text>
      <Each of={p.value.content.projects} key={(v) => v.project_id}>
        {(v) => (
          <View class="gap-1">
            <Text class="text-xs font-medium text-muted-foreground">
              {p.scope.projects.find((r) => r.project_id === v().project_id)?.name +
                " · " +
                v().project_id}
            </Text>
            <Text class="text-sm text-foreground">{v().markdown}</Text>
          </View>
        )}
      </Each>
    </View>
  );
}
function Panel(p: Props) {
  const id = p.missionId,
    life = new AbortController();
  const references = useSpecificationReferences(api.references, life.signal);
  const previousReferences = useSpecificationReferences(api.references, life.signal);
  const scope = signal<Scope | null>(null),
    chat = signal<ConversationSnapshot | null>(null),
    spec = signal<MissionSpecification | null>(null);
  const plan = signal<OrchestrationSubmission | null>(null),
    planChoice = signal<{ id: string; mode: Mode } | null>(null),
    planApproval = signal<{ id: string; mode: Mode } | null>(null);
  const standaloneSpecification = signal(false);
  const showingSpecification = () => p.showSpecification ?? standaloneSpecification();
  const openSpecification = p.onOpenSpecification ?? (() => standaloneSpecification.set(true));
  const pending = signal(""),
    uncertain = signal(false),
    issue = signal(""),
    loadError = signal("");
  const text = signal("");
  const localKey = signal("");
  const submitting = signal<SubmitMissionTurn | null>(null);
  const storageIssue = signal("");
  const picker = useModelPicker();
  const edit = signal<SpecificationContent | null>(null),
    base = signal(0),
    conflict = signal(false);
  const older = signal<SpecificationRevision | null>(null),
    historyBusy = signal(false);
  let generation = 0,
    historyGeneration = 0,
    timer: ReturnType<typeof setTimeout> | undefined,
    job: Job | null = null;
  let backoff = 1000;
  const cur = () => spec()?.current ?? null;
  const head = () => cur()?.revision ?? 0;
  const currentReferences = () => {
    const state = references.state();
    return state?.revision === head() ? state : null;
  };
  const currentCheck = () => {
    const check = cur()?.content.verification_check;
    const snapshot = currentReferences()?.check;
    return check?.source === "mission_worktree" && check.script === snapshot?.path
      ? snapshot
      : undefined;
  };
  effect(() => {
    const projectScope = scope();
    const revision = head();
    if (projectScope && revision > 1 && !p.readOnly) {
      untracked(() => void previousReferences.load(projectScope, revision - 1));
    }
  });
  const documentChanges = () => {
    const saved = currentReferences()?.items;
    const previous = previousReferences.state();
    const revision = head();
    if (!saved || (revision > 1 && (previous?.revision !== revision - 1 || !previous.items))) {
      return [];
    }
    const documents = (items: typeof saved) =>
      new Map(
        items.flatMap(({ source, text }) =>
          source.kind === "mission" ? [[source.name, text] as const] : [],
        ),
      );
    const before = documents(revision === 1 ? [] : (previous?.items ?? []));
    const after = documents(saved);
    return textChanges(
      "Specification documents",
      [...new Set([...before.keys(), ...after.keys()])].map((path) => ({
        path,
        before: before.get(path),
        after: after.get(path),
      })),
    );
  };
  const locked = () => p.readOnly || scope()?.phase !== "specify";
  const occupied = () => !!pending() || uncertain() || !scope() || !chat() || !spec();
  const blocked = () => locked() || occupied();
  const retryBlocked = () => !!pending() || (job?.kind === "spec" && locked());
  const canConverse = () =>
    !p.phaseUnavailable &&
    !loadError() &&
    !!localKey() &&
    (!!p.showLeaderComposer || !locked()) &&
    (chat()?.can_message_leader ?? (!p.showLeaderComposer && !locked()));
  const messageBlocked = () => !canConverse() || occupied();
  const activeTurn = () => chat()?.turns.find(active);
  const canQueue = () => !messageBlocked() && nonblank(text(), 8 * KiB);
  const canSend = () => !activeTurn() && canQueue();
  const canStop = () => !messageBlocked() && !!activeTurn() && !job;
  const changed = () => !!edit() && !sameContent(edit()!, cur()?.content ?? blank());
  function stopTimer() {
    if (timer !== undefined) clearTimeout(timer);
    timer = undefined;
  }
  function schedule(ms: number) {
    stopTimer();
    if (!life.signal.aborted) timer = setTimeout(() => void refresh(), ms);
  }
  cleanup(() => {
    generation++;
    historyGeneration++;
    stopTimer();
    life.abort();
  }); // No cancel POST on unmount.
  function adopt(next: MissionSpecification) {
    const prior = spec();
    if (
      prior?.current &&
      (!next.current ||
        next.current.revision < prior.current.revision ||
        (next.current.revision === prior.current.revision &&
          !sameRevision(prior.current, next.current)))
    )
      throw new Error("Invalid revision sequence");
    if (
      prior?.approved_revision &&
      (!next.approved_revision || next.approved_revision < prior.approved_revision)
    )
      throw new Error("Invalid approval sequence");
    if (edit() && base() !== (next.current?.revision ?? 0)) conflict.set(true);
    spec.set(next);
    const currentScope = scope();
    if (currentScope && next.current) void references.load(currentScope, next.current.revision);
    p.onBuildReviewAvailable?.(!!next.current && next.approved_revision === next.current.revision);
  }
  async function restore(m: Scope, c: ConversationSnapshot, alive: () => boolean) {
    if (localKey()) return;
    const key = draftKey(m);
    const draft = await readDraft(key).catch(() => undefined);
    if (!alive()) return;
    if (draft === undefined) {
      storageIssue.set("Could not recover saved feedback on this device. Retrying…");
      return;
    }
    storageIssue.set("");
    if (draft) {
      const accepted =
        draft.request_id !== null &&
        c.turns.some(
          (turn) =>
            turn.request_id === draft.request_id &&
            turn.user_text === draft.text &&
            (draft.selection === null || sameSelection(turn.selection, draft.selection)),
        );
      if (!accepted || draft.composer) {
        text.set(draft.composer?.text ?? draft.text);
        picker.selection.set(draft.composer ? draft.composer.selection : draft.selection);
      }
      if (!accepted) {
        if (draft.request_id !== null) {
          const { composer, ...request } = draft;
          const payload = { ...request, request_id: draft.request_id };
          submitting.set(payload);
          job = messageJob(m, payload, composer);
          uncertain.set(true);
          issue.set("Delivery not confirmed. Retry only the same request.");
        }
      }
    }
    localKey.set(key);
  }
  effect(() => {
    const key = localKey();
    if (!key || submitting()) return;
    const draft = { request_id: null, text: text(), selection: picker.selection() };
    if (bytes(draft.text) > 8 * KiB) {
      storageIssue.set("Messages are limited to 8 KiB. The longer draft is not saved.");
      return;
    }
    void saveDraft(key, draft).then(
      () => {
        if (!life.signal.aborted && !submitting() && text() === draft.text) storageIssue.set("");
      },
      () => {
        if (!life.signal.aborted) storageIssue.set("Could not save this draft on this device.");
      },
    );
  });
  async function refresh() {
    if (p.canLoadConversation === false || pending() || life.signal.aborted) return;
    stopTimer();
    const seq = ++generation,
      alive = () => !life.signal.aborted && seq === generation;
    try {
      const m = await api.scopeFor(id, life.signal);
      if (!alive()) return;
      if (scope() && scope()!.conversation_id !== m.conversation_id) throw new Error();
      const [c, v, o] = await Promise.all([
        api.conversation(m, life.signal),
        api.specification(m, life.signal),
        orchestration.submission(id, life.signal).catch(() => plan()),
      ]);
      if (!alive()) return;
      await restore(m, c, alive);
      if (!alive()) return;
      scope.set(m);
      adopt(v);
      chat.set(c);
      if (!sameSubmission(plan(), o)) plan.set(o);
      loadError.set("");
      backoff = 1000;
    } catch (e) {
      if (!alive()) return;
      loadError.set(
        e instanceof api.SpecifyError
          ? "Cannot refresh: " + e.code
          : p.showLeaderComposer
            ? "Could not refresh the Mission conversation. Retrying…"
            : "Could not sync Specify. Retrying…",
      );
      backoff = Math.min(10000, backoff * 2);
    } finally {
      if (alive()) schedule(loadError() ? backoff : activeTurn() ? 750 : 5000);
    }
  }
  async function attempt() {
    const op = job;
    if (!op || life.signal.aborted || pending()) return;
    // An uncertain message can be explicitly replayed after the gate closes.
    // The Host resolves its receipt before checking the current phase.
    if (op.kind === "spec" ? locked() : !uncertain() && !canConverse()) return;
    stopTimer();
    ++generation;
    uncertain.set(false);
    pending.set(op.label);
    issue.set("");
    try {
      const apply = await op.perform();
      if (life.signal.aborted) return;
      apply();
      job = null;
    } catch (e) {
      if (life.signal.aborted) return;
      if (e instanceof BuildIssue && e.code !== "store_unavailable") {
        job = null;
        if (e.specification) adopt(e.specification);
        issue.set(buildFailure[e.code] ?? "Build approval failed: " + e.code + ".");
        return;
      }
      if (e instanceof api.SpecifyError && e.code !== "store_unavailable") {
        job = null;
        if (op.kind === "message") submitting.set(null);
        if (
          op.kind === "message" &&
          (e.code === "leader_messaging_closed" || e.code === "mission_not_in_specify")
        ) {
          const c = chat();
          if (c) chat.set({ ...c, can_message_leader: false });
          issue.set("The Mission phase changed. The Host did not accept this request.");
          p.onPhaseConflict?.();
          return;
        }
        if (e.current) {
          adopt(e.current);
          conflict.set(true);
          older.set(null);
        }
        if (op.kind === "spec" && e.code === "mission_not_in_specify") {
          issue.set("The Mission left Specify. Refresh to see its current phase.");
          p.onPhaseConflict?.();
          return;
        }
        issue.set(
          e.current
            ? "The specification changed. Review the current text before continuing."
            : e.code === "build_recovery_stale"
              ? "Build preparation changed. Check its current status before asking again."
              : "Host rejected the request: " + e.code + ".",
        );
      } else {
        uncertain.set(true);
        issue.set("The Host may have recorded this action. Retry only the same request.");
      }
    } finally {
      if (!life.signal.aborted) {
        pending.set("");
        void refresh();
      }
    }
  }
  function start(label: string, perform: Job["perform"]) {
    if (blocked() || job) return;
    job = { label, perform, kind: "spec" };
    void attempt();
  }
  function confirmTurn(t: MissionTurn) {
    const c = chat();
    if (!c) return;
    const turns = c.turns.some((it) => it.turn_id === t.turn_id)
      ? c.turns.map((it) => (it.turn_id === t.turn_id ? t : it))
      : [...c.turns, t];
    chat.set({ ...c, turns, default_selection: turns[turns.length - 1].selection });
  }
  function messageJob(
    m: Scope,
    payload: SubmitMissionTurn,
    composer?: Pick<SubmitMissionTurn, "text" | "selection">,
  ): Job {
    return {
      kind: "message",
      label: "Sending message…",
      perform: async () => {
        // Commit the immutable retry envelope before the network can see it.
        try {
          await saveDraft(localKey(), { ...payload, composer });
          if (!life.signal.aborted) storageIssue.set("");
        } catch {
          if (!life.signal.aborted)
            storageIssue.set("Could not save the request. Retry when local storage is available.");
          throw new Error("Request not sent");
        }
        if (life.signal.aborted) throw new Error("Closed");
        const turn = await api.submit(m, payload, life.signal);
        return () => {
          confirmTurn(turn);
          if (!payload.recovery_build_id) {
            text.set("");
            picker.selection.set(null);
          }
          submitting.set(null);
        };
      },
    };
  }
  function send() {
    if (!canSend() || job) return;
    const payload = {
      request_id: crypto.randomUUID(),
      text: text(),
      selection: picker.selection(),
    };
    if (bytes(JSON.stringify(payload)) > 64 * KiB) {
      issue.set("This message and runtime selection exceed the 64 KiB request limit.");
      return;
    }
    submitting.set(payload);
    job = messageJob(scope()!, payload);
    void attempt();
  }
  const canAskBuildRecovery = () => !messageBlocked() && !activeTurn() && !job;
  function askBuildRecovery(build: string, message: string) {
    if (!canAskBuildRecovery()) return;
    const payload = {
      request_id: crypto.randomUUID(),
      text: message,
      selection: null,
      recovery_build_id: build,
    };
    const composer =
      bytes(text()) <= 8 * KiB ? { text: text(), selection: picker.selection() } : undefined;
    submitting.set(payload);
    job = messageJob(scope()!, payload, composer);
    void attempt();
  }
  function cancel() {
    const target = activeTurn(),
      m = scope();
    if (!target || !m || !canStop()) return;
    const payload = { request_id: crypto.randomUUID(), expected_turn_id: target.turn_id };
    job = {
      kind: "cancel",
      label: "Cancelling turn…",
      perform: async () => {
        const t = await api.cancel(m, payload, life.signal);
        return () => confirmTurn(t);
      },
    };
    void attempt();
  }
  function beginEdit() {
    if (blocked()) return;
    older.set(null);
    ++historyGeneration;
    historyBusy.set(false);
    base.set(head());
    edit.set(cur()?.content ?? blank());
    conflict.set(false);
    issue.set("");
  }
  function appendix(id: string, value: string | null) {
    const c = edit();
    if (!c || blocked()) return;
    const entries = c.projects.filter((v) => v.project_id !== id);
    if (value !== null) entries.push({ project_id: id, markdown: value });
    entries.sort((a, b) => (a.project_id < b.project_id ? -1 : 1));
    edit.set({ ...c, projects: entries });
  }
  function save() {
    const m = scope(),
      content = edit();
    if (!m || !content || conflict() || !changed() || !isContent(content, m)) return;
    const payload = { request_id: crypto.randomUUID(), expected_revision: base(), content };
    start("Saving revision…", async () => {
      const v = await api.save(m, payload, life.signal);
      return () => {
        edit.set(null);
        conflict.set(false);
        older.set(null);
        if (head() < v.revision)
          adopt({
            mission_id: id,
            current: v,
            approved_revision: spec()?.approved_revision ?? null,
          });
        issue.set("Saved revision " + v.revision + ".");
      };
    });
  }
  function approve() {
    const v = cur(),
      m = scope();
    if (!v || !m || edit() || older() || conflict() || v.revision === spec()?.approved_revision)
      return;
    const payload = { request_id: crypto.randomUUID(), revision: v.revision };
    start("Approving revision…", async () => {
      const proof = await api.approve(m, payload, v, life.signal);
      return () => {
        if (spec() && (spec()!.approved_revision ?? 0) < proof.revision)
          adopt({ ...spec()!, approved_revision: proof.revision });
        issue.set("Approved revision " + proof.revision + ". Build has not been requested.");
      };
    });
  }
  async function history(n: number) {
    const m = scope();
    if (!m || edit() || pending() || uncertain() || n < 1 || n > head()) return;
    const seq = ++historyGeneration;
    historyBusy.set(true);
    try {
      const v = await api.historical(m, n, life.signal);
      if (!life.signal.aborted && seq === historyGeneration) {
        older.set(v.revision === head() ? null : v);
        issue.set("");
      }
    } catch {
      if (!life.signal.aborted && seq === historyGeneration)
        issue.set("Could not load that revision.");
    } finally {
      if (!life.signal.aborted && seq === historyGeneration) historyBusy.set(false);
    }
  }
  const kickoffAttemptId = () =>
    scope()?.leader_attempt?.attempt_id ?? p.mission?.leader_attempt.attempt_id;
  const turns = (): ConversationTurn[] => {
    const conversation = chat();
    if (conversation) return conversation.turns;
    const mission = p.mission;
    if (!mission) return [];
    return [
      {
        ...mission.leader_attempt,
        turn_id: mission.conversation_id,
        origin: "approval",
        user_text: mission.brief.objective,
        selection: mission.leader_selection,
      },
    ];
  };
  const specificationTurnId = () => {
    const source = cur()?.source_turn_id;
    const history = turns();
    if (source && history.some((turn) => turn.turn_id === source)) return source;
    if (source && source === kickoffAttemptId()) return history[0]?.turn_id;
    return (
      history.findLast((turn) => turn.status === "completed")?.turn_id ?? history.at(-1)?.turn_id
    );
  };
  const planTurnId = () => {
    const submission = plan();
    if (!submission) return undefined;
    return turns().some((turn) => turn.turn_id === submission.source_turn_id)
      ? submission.source_turn_id
      : undefined;
  };
  const planApproved = () => {
    const submission = plan();
    if (!submission) return false;
    if (submission.approved_mode) return true;
    if (planApproval()?.id === submission.submission_id) return true;
    // A recorded Build authorization for this revision implies the approval it read.
    return locked() && spec()?.approved_revision === submission.revision;
  };
  const planApprovedMode = (): Mode | null => {
    const submission = plan();
    if (!submission || !planApproved()) return null;
    if (submission.approved_mode) return submission.approved_mode;
    const known = planApproval();
    return known?.id === submission.submission_id ? known.mode : null;
  };
  const planStale = () => {
    const submission = plan();
    return !!submission && submission.revision !== head();
  };
  const planFrozen = () => locked() && !planApproved();
  const planMode = (): Mode => {
    const submission = plan();
    if (!submission) return "seq";
    const approved = planApprovedMode();
    if (approved) return approved;
    const choice = planChoice();
    if (choice?.id === submission.submission_id) {
      if (choice.mode === "seq" || submission.modes[choice.mode]) return choice.mode;
    }
    return "seq";
  };
  function choosePlanMode(mode: Mode) {
    const submission = plan();
    if (submission && (mode === "seq" || submission.modes[mode])) {
      planChoice.set({ id: submission.submission_id, mode });
    }
  }
  function planApprovalBlocker(): string | undefined {
    if (planStale() || planApproved()) return;
    const revision = cur();
    if (!revision) return;
    const drafted = revision.content.verification_check?.source === "mission_worktree";
    if (planMode() !== "max" && !drafted) return;
    const code =
      plan()?.max_blocker ??
      (!revision.content.verification_check?.script ? "contract_freeze_check_required" : null);
    if (!code && drafted && !currentCheck()) {
      const files = currentReferences();
      return files?.failed || files?.items
        ? "The captured verification script could not be loaded. Ask the Leader to capture it again."
        : "Loading the reviewed verification script…";
    }
    if (!code) return;
    if (code === "contract_freeze_single_project_required") return buildFailure[code];
    return (
      (buildFailure[code] ?? "Max Parallel prerequisites are incomplete.") +
      " Ask the Leader to update the specification and submit the plan again."
    );
  }
  function approvePlan() {
    const submission = plan(),
      m = scope();
    if (
      !submission ||
      !cur() ||
      !m ||
      blocked() ||
      planApproved() ||
      planStale() ||
      planApprovalBlocker()
    )
      return;
    const mode = planMode(),
      buildRequest = crypto.randomUUID();
    // One human approval: the Host seals the reviewed revision and authorizes the
    // Build in the same transaction as this exact submission and mode.
    start("Starting Build…", async () => {
      const preview = await getPreview(id, life.signal);
      await approveBuild(preview, buildRequest, life.signal, {
        submission_id: submission.submission_id,
        mode,
      });
      return () => {
        planApproval.set({ id: submission.submission_id, mode });
        issue.set("Build preparation started for the " + modeLabel[mode] + " plan.");
      };
    });
  }
  const canRetryLeader = () => {
    const status = p.mission?.leader_attempt.status;
    const current = chat()?.turns.find((turn) => turn.origin === "approval");
    return (
      !!p.retryLeader &&
      (status === "failed" || status === "interrupted") &&
      (!current || current.status === "failed" || current.status === "interrupted")
    );
  };
  effect(() => {
    // Phase changes and reconnection also refresh the conversation capability.
    if (p.canLoadConversation === false) return;
    const available = !p.phaseUnavailable;
    if (p.showLeaderComposer || available) untracked(() => void refresh());
  });
  effect(() => {
    if (messageBlocked()) untracked(() => picker.setOpen(false));
  });
  return (
    <View class="min-h-0 flex-1">
      {!p.onOpenSpecification && showingSpecification() && (
        <View class="items-start px-4 pt-2">
          <ActionButton
            variant="secondary"
            label="Back to chat"
            onPress={() => standaloneSpecification.set(false)}
          />
        </View>
      )}
      <If when={!scope() && !loadError() && !p.mission}>
        <Text class="px-4 pt-3 text-sm text-muted-foreground">Loading Specify…</Text>
      </If>
      <If when={loadError() || storageIssue() || pending() || issue()}>
        {(msg) => <Text class="px-4 pt-2 text-xs text-muted-foreground">{msg()}</Text>}
      </If>
      <If when={uncertain()}>
        <View class="items-start px-4 pt-2">
          <ActionButton
            variant="secondary"
            label="Retry same request"
            disabled={retryBlocked()}
            onPress={() => void attempt()}
          />
        </View>
      </If>
      <If when={scope() && locked() && !p.showLeaderComposer && !showingSpecification()}>
        <Text class="px-4 pt-2 text-xs text-muted-foreground">
          Read-only · Specify changes are unavailable.
        </Text>
        <If when={text()}>
          <Text class="px-4 pt-2 text-sm text-foreground">{"Draft: " + text()}</Text>
        </If>
      </If>
      <View class={!showingSpecification() ? "min-h-0 flex-1" : "hidden"}>
        <SpecifyConversation
          turns={turns()}
          conversationId={chat()?.conversation_id ?? p.mission?.conversation_id}
          kickoffAttemptId={kickoffAttemptId()}

          context={{
            title: "Leader",
            scope: p.mission?.projects.map(({ name }) => name).join(" · "),
            turns: turns().map((turn) => ({
              id: turn.turn_id,
              operationId: turn.origin === "approval" ? kickoffAttemptId() : undefined,
              userText: turn.user_text,
              reply: turn.assistant_text,
              activity: turn.activity,
              status: turn.status,
              selection: turn.selection,
            })),
            assignment: (
              <If when={p.mission?.brief.objective}>
                <Text class="text-xs font-semibold text-muted-foreground">Mission objective</Text>
                <Text class="text-sm text-foreground">{p.mission?.brief.objective}</Text>
              </If>
            ),
            references: (
              <If
                when={head()}
                else={
                  <Text class="text-xs text-muted-foreground">No specification is saved yet.</Text>
                }
              >
                <Text class="text-xs text-muted-foreground">
                  Saved specification references for the Mission.
                </Text>
                <SpecificationDocuments
                  revision={head()}
                  scope={scope()}
                  references={currentReferences()?.items}
                  failed={!!currentReferences()?.failed}
                  onOpenSpecification={openSpecification}
                  onOpenDocument={p.onOpenDocument}
                />
              </If>
            ),
          }}
          proposalDocuments={
            <SpecificationDocuments
              revision={head()}
              scope={scope()}
              references={currentReferences()?.items}
              failed={!!currentReferences()?.failed}
              onOpenSpecification={openSpecification}
              onOpenDocument={p.onOpenDocument}
            />
          }
          onOpenExplore={p.onOpenExplore}
          retry={canRetryLeader() ? p.retryLeader : undefined}
          retryBusy={p.retryBusy}
          retryLabel={p.retryUncertain ? "Resend same retry" : "Retry Leader turn"}
          specificationTurnId={specificationTurnId()}
          specificationCard={
            <If when={cur() && !locked()}>
              <If when={p.onOpenDocument}>
                {(open) => (
                  <ChangesCard
                    id={"specification-changes:" + head()}
                    projects={documentChanges()}
                    onOpenDocument={open()}
                  />
                )}
              </If>
              <SpecificationCard
                title={
                  spec()?.approved_revision === head()
                    ? "Specification approved"
                    : "Specification ready"
                }
                revision={head()}
                scope={scope()}
                references={currentReferences()?.items}
                failed={!!currentReferences()?.failed}
                onOpenSpecification={openSpecification}
                onOpenDocument={p.onOpenDocument}
                testID="specification-checkpoint-files"
                headerAction={
                  spec()?.approved_revision === head() && p.onReviewBuild ? (
                    <ActionButton
                      size="compact"
                      label="Review Build"
                      onPress={() => p.onReviewBuild?.()}
                    />
                  ) : undefined
                }
              />
            </If>
          }
          orchestrationTurnId={planTurnId()}
          orchestrationCard={
            <If when={plan()}>
              {(submission) => (
                <OrchestrationPlan
                  submission={submission()}
                  mode={planMode()}
                  approved={planApproved()}
                  approvedMode={planApprovedMode()}
                  frozen={planFrozen()}
                  stale={planStale()}
                  busy={!!pending()}
                  disabled={blocked()}
                  approvalBlocker={planApprovalBlocker()}
                  verificationScript={
                    planStale() ? undefined : cur()?.content.verification_check?.script
                  }
                  verificationDocument={
                    p.onOpenDocument && !planStale() && currentCheck() ? (
                      <VerificationCheckDocument
                        mission={p.missionId}
                        revision={submission().revision}
                        snapshot={currentCheck()!}
                        onOpenDocument={p.onOpenDocument}
                      />
                    ) : undefined
                  }
                  projectName={(projectId) =>
                    scope()?.projects.find((project) => project.project_id === projectId)?.name ??
                    "Project"
                  }
                  onMode={choosePlanMode}
                  onApprove={approvePlan}
                />
              )}
            </If>
          }
          checkpoint={
            <>
              <If when={p.buildActivity}>
                {(render) => render()(askBuildRecovery, canAskBuildRecovery)}
              </If>
              {p.reviewActivity}
            </>
          }
          showComposer={!!p.showLeaderComposer || (!!chat() && !locked())}
          readOnlyModel={
            <ComposerModelPicker
              picker={picker}
              defaultSelection={chat()?.default_selection ?? p.mission?.leader_selection}
              readOnly
            />
          }
          composer={(contextUsage, approvalPending) => (
            <View class="gap-2">
              <If when={p.showLeaderComposer && chat() && !chat()?.can_message_leader}>
                <Text class="text-xs text-muted-foreground">
                  The Host isn’t accepting new Leader messages.
                </Text>
              </If>
              <If when={chat()?.turns.at(-1)}>
                {(last) => (
                  <If when={last().origin === "message" && !!last().error_code}>
                    <View class="items-end">
                      <ActionButton
                        variant="secondary"
                        label="Copy last message to composer"
                        disabled={messageBlocked() || !!text()}
                        onPress={() => {
                          text.set(last().user_text);
                          picker.selection.set(last().selection);
                        }}
                      />
                    </View>
                  </If>
                )}
              </If>
              <ChatComposer
                contextUsage={contextUsage}
                inputId="specify-message"
                label={p.showLeaderComposer ? "Message Leader" : "Message Specify"}
                agentName={p.showLeaderComposer ? "Leader" : "Specify"}
                streaming={!!activeTurn()}
                approvalPending={approvalPending()}
                canQueue={canQueue()}
                canStop={canStop()}
                onStop={cancel}
                disabled={messageBlocked()}
                value={text()}
                permission={
                  p.permission ??
                  (p.mission?.permission_mode ? { mode: p.mission.permission_mode } : undefined)
                }
                canSend={canSend()}
                onChange={text.set}
                onSend={send}
                picker={picker}
                defaultSelection={chat()?.default_selection ?? p.mission?.leader_selection}
                projectScope={
                  <MissionProjectsPopover
                    projects={scope()?.projects ?? p.mission?.projects ?? []}
                  />
                }
              />
            </View>
          )}
        />
      </View>
      <If when={showingSpecification() ? spec() : null}>
        {(v) => (
          <Scroll class="min-h-0 flex-1">
            <View class="w-full max-w-[890px] gap-2 self-center p-4">
              <Text class="text-sm font-semibold text-foreground">Mission specification</Text>
              <Text class="text-sm text-muted-foreground">
                {v().approved_revision === null
                  ? "Not approved"
                  : v().approved_revision === head()
                    ? "Approved · revision " + head()
                    : "Approval outdated · revision " +
                      v().approved_revision +
                      " approved; current is " +
                      head()}
              </Text>
              <If when={!cur()}>
                <Text class="text-sm text-muted-foreground">No specification yet.</Text>
              </If>
              <If when={!edit() || conflict() || locked()}>
                <If when={older() ?? cur()}>
                  {(r) => <RevisionText value={r()} scope={scope()!} />}
                </If>
              </If>
              <If when={!locked() ? edit() : null}>
                {(draft) => (
                  <View class="gap-2">
                    <Text class="text-sm font-medium text-foreground">
                      {"Editing from revision " + base()}
                    </Text>
                    <MarkdownField
                      label="Shared Markdown"
                      value={draft().markdown}
                      disabled={blocked()}
                      change={(markdown) => edit.set({ ...draft(), markdown })}
                    />
                    <Each of={scope()!.projects} key={(p) => p.project_id}>
                      {(project) => (
                        <View class="gap-1">
                          <Text class="text-xs text-muted-foreground">{project().project_id}</Text>
                          <If
                            when={draft().projects.find(
                              (x) => x.project_id === project().project_id,
                            )}
                            else={
                              <ActionButton
                                label={"Add appendix: " + project().name}
                                disabled={blocked()}
                                onPress={() => appendix(project().project_id, "")}
                              />
                            }
                          >
                            {(item) => (
                              <View class="gap-1">
                                <MarkdownField
                                  label={project().name + " appendix"}
                                  value={item().markdown}
                                  disabled={blocked()}
                                  change={(s) => appendix(project().project_id, s)}
                                />
                                <ActionButton
                                  label={"Remove appendix: " + project().name}
                                  disabled={blocked()}
                                  onPress={() => appendix(project().project_id, null)}
                                />
                              </View>
                            )}
                          </If>
                        </View>
                      )}
                    </Each>
                    <If when={!isContent(draft(), scope()!)}>
                      <Text class="text-xs text-muted-foreground">
                        Shared Markdown is required. Limits: 48 KiB shared, 16 KiB per appendix, 64
                        KiB total.
                      </Text>
                    </If>
                    <ActionButton
                      label="Save specification"
                      disabled={
                        blocked() || conflict() || !changed() || !isContent(draft(), scope()!)
                      }
                      onPress={save}
                    />
                    <If when={conflict()}>
                      <Text class="text-sm text-foreground">
                        Your edits are still here. Compare them with the current revision above.
                      </Text>
                      <ActionButton
                        label={"Reapply edits to revision " + head()}
                        disabled={blocked()}
                        onPress={() => {
                          base.set(head());
                          conflict.set(false);
                          issue.set("");
                        }}
                      />
                    </If>
                    <ActionButton
                      label={conflict() ? "Discard edits and load current" : "Discard edits"}
                      disabled={blocked()}
                      onPress={() => {
                        edit.set(null);
                        conflict.set(false);
                        issue.set("");
                      }}
                    />
                  </View>
                )}
              </If>
              <If when={!edit()}>
                <If when={(older()?.revision ?? head()) > 1}>
                  <ActionButton
                    label="Previous revision"
                    disabled={historyBusy() || !!pending() || uncertain()}
                    onPress={() => void history((older()?.revision ?? head()) - 1)}
                  />
                </If>
                <If when={older()}>
                  <ActionButton
                    label={"Return to current revision " + head()}
                    onPress={() => {
                      ++historyGeneration;
                      older.set(null);
                      historyBusy.set(false);
                    }}
                  />
                </If>
                <If when={!older() && !locked()}>
                  <If when={cur() && v().approved_revision === head() && p.onReviewBuild}>
                    <View class="items-start">
                      <ActionButton label="Review Build" onPress={() => p.onReviewBuild?.()} />
                    </View>
                  </If>
                  <ActionButton
                    label={cur() ? "Edit specification" : "Write specification"}
                    disabled={blocked() || historyBusy()}
                    onPress={beginEdit}
                  />
                  <If when={conflict()}>
                    <ActionButton
                      label={"Review current revision " + head()}
                      disabled={blocked()}
                      onPress={() => {
                        conflict.set(false);
                        issue.set("");
                      }}
                    />
                  </If>
                  <If when={cur() && head() !== v().approved_revision}>
                    <ActionButton
                      label={"Approve specification revision " + head()}
                      disabled={blocked() || conflict() || historyBusy()}
                      onPress={approve}
                    />
                  </If>
                </If>
              </If>
            </View>
          </Scroll>
        )}
      </If>
    </View>
  );
}

export function SpecifyPanel(p: Props): JSX.Element {
  return (
    <Each of={[p.missionId]} key={(id) => id}>
      {(id) => (
        <Panel
          missionId={id()}
          readOnly={p.readOnly}
          phaseUnavailable={p.phaseUnavailable}
          onPhaseConflict={p.onPhaseConflict}
          showLeaderComposer={p.showLeaderComposer}
          onBuildReviewAvailable={p.onBuildReviewAvailable}
          onReviewBuild={p.onReviewBuild}
          buildActivity={p.buildActivity}
          showSpecification={p.showSpecification}
          onOpenSpecification={p.onOpenSpecification}
          onOpenExplore={p.onOpenExplore}
          onOpenDocument={p.onOpenDocument}
          mission={p.mission}
          permission={p.permission}
          canLoadConversation={p.canLoadConversation}
          retryLeader={p.retryLeader}
          retryUncertain={p.retryUncertain}
          retryBusy={p.retryBusy}
        />
      )}
    </Each>
  );
}
