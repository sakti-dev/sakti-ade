import type { PermissionMode } from "~/contracts/permission-mode";
import { cleanup, effect, Scroll, signal, Text, untracked, View } from "nsh";
import { ActionButton } from "~/shared/ui/plan-controls";
import { TransitionCard } from "~/domains/chat/components/TransitionCard";
import { ChatMarkdown } from "~/domains/chat/components/ChatMarkdown";
import type { ChatDocument } from "~/domains/chat/components/ExploreRunTabs";
import { CompactProposal } from "./CompactProposal";
import { approveProposal, getProposal, reviseProposal, ServiceError } from "../api";
import { defaultLeader } from "./default-leader";
import { Editor, Review, selectionLabel } from "../review";
import {
  input,
  sameSelection,
  type AgentSelection,
  type Proposal,
  type ProposalInput,
} from "../wire";

type Edit = { p: Proposal; input: ProposalInput; id: string; kind: "edit" };
type Approval = {
  p: Proposal;
  chosen: AgentSelection;
  permissionMode?: PermissionMode;
  kind: "approve";
};
const printable = (e: unknown) =>
  e instanceof ServiceError ? e.code : "Invalid or unavailable Host response";

function proposalMarkdown(proposal: Proposal) {
  const { brief, projects } = proposal;
  const bullets = (items: string[]) =>
    items.map((item) => "- " + item.replaceAll("\n", "\n  ")).join("\n");
  return [
    brief.objective,
    brief.constraints.length ? "## Constraints\n\n" + bullets(brief.constraints) : "",
    "## Acceptance criteria\n\n" + bullets(brief.acceptance_criteria),
    "## Projects\n\n" +
      bullets(
        projects.map(
          (project) =>
            project.name + " · `" + project.base_branch + "`\n\n  `" + project.base_commit + "`",
        ),
      ),
    brief.exploration_ids.length
      ? "## Exploration references\n\n" + bullets(brief.exploration_ids)
      : "",
    brief.explore_worker_ids?.length
      ? "## Attached Explore reports\n\n" + bullets(brief.explore_worker_ids)
      : "",
  ]
    .filter(Boolean)
    .join("\n\n");
}
function draftOf(p: Proposal): ProposalInput {
  return {
    brief: p.brief,
    projects: p.projects.map(({ project_id, base_branch }) => ({ project_id, base_branch })),
    leader_selection: p.leader_selection,
  };
}
export function MissionProposalCard(props: {
  initial: Proposal;
  compact?: boolean;
  permissionMode?: PermissionMode;
  onOpenDocument?: (document: ChatDocument) => void;
  onOpenMission(id: string): void;
}) {
  const initial = props.initial;
  const p = signal(initial);
  const suggested = signal<AgentSelection | null>(null),
    defaultNote = signal("");
  const edit = signal<ProposalInput | null>(null),
    blocked = signal(false),
    staleEdit = signal(false);
  const busy = signal(false),
    uncertain = signal<Edit | Approval | null>(null),
    notice = signal("");
  const scope = new AbortController();
  cleanup(() => scope.abort());
  async function refreshDefault() {
    try {
      const selected = await defaultLeader(scope.signal);
      if (!scope.signal.aborted) {
        suggested.set(selected);
        defaultNote.set(selected ? "" : "Set a default agent in Settings → Providers.");
      }
      return selected;
    } catch {
      if (!scope.signal.aborted)
        defaultNote.set("Could not load the default agent. Try creating the Mission again.");
      return null;
    }
  }
  if (initial.status === "draft") void refreshDefault();
  const effective = suggested;
  const frozen = () => busy() || !!uncertain();
  const needsRevision = () =>
    p().leader_selection !== null && !sameSelection(p().leader_selection, effective());
  effect(() => {
    const next = props.initial;
    if (busy() || uncertain()) return;
    untracked(() => {
      const prior = p();
      if (
        next.proposal_id !== prior.proposal_id ||
        next.origin_request_id !== prior.origin_request_id ||
        prior.status === "approved" ||
        next.revision < prior.revision ||
        (next.revision === prior.revision && next.status === prior.status)
      )
        return;
      p.set(next);
      if (edit()) staleEdit.set(true);
      blocked.set(false);
    });
  });
  function startEdit() {
    if (!frozen() && p().status === "draft") edit.set(draftOf(p()));
  }
  async function submit(op: Approval | Edit) {
    if (busy() || scope.signal.aborted) return;
    busy.set(true);
    notice.set("");
    try {
      if (op.kind === "approve") {
        const result = await approveProposal(op.p, op.chosen, scope.signal, op.permissionMode);
        if (scope.signal.aborted) return;
        uncertain.set(null);
        p.set(result.proposal);
        props.onOpenMission(result.mission.mission_id);
      } else {
        const next = await reviseProposal(op.p, op.input, op.id, scope.signal);
        if (scope.signal.aborted) return;
        p.set(next);
        edit.set(null);
        blocked.set(false);
        staleEdit.set(false);
        uncertain.set(null);
        notice.set("Revision saved. Review the resolved commits before approving.");
      }
    } catch (e) {
      if (scope.signal.aborted) return;
      if (!(e instanceof ServiceError)) {
        uncertain.set(op);
        notice.set(
          props.compact
            ? "Response not confirmed. Retry the same request."
            : "Response not confirmed. Retry the same request or reload the proposal.",
        );
        return;
      }
      uncertain.set(null);
      const d = e.detail;
      if (d) {
        p.set(d.proposal);
        blocked.set(d.code === "base_changed");
        staleEdit.set(!!edit() && op.p.revision !== d.proposal.revision);
        notice.set(
          d.code === "base_changed" && props.compact
            ? "A base branch changed. Ask Captain to prepare an updated proposal."
            : d.code === "base_changed"
              ? "Base changed. Save a revision to resolve the refs again.\n" +
                d.changed_projects
                  .map(
                    (c) =>
                      c.project_id +
                      ": " +
                      c.expected_commit +
                      " → " +
                      (c.current_commit ?? "ref removed"),
                  )
                  .join("\n")
              : d.code === "stale_revision"
                ? "Revision changed. Review the current proposal before continuing."
                : "Already approved. Open the existing Mission.",
        );
      } else
        notice.set(
          "Request rejected: " +
            e.code +
            (props.compact ? "." : ". Review or reload the proposal."),
        );
    } finally {
      if (!scope.signal.aborted) busy.set(false);
    }
  }
  async function approve() {
    if (
      p().status !== "draft" ||
      frozen() ||
      edit() ||
      blocked() ||
      (!props.compact && (needsRevision() || !effective()))
    )
      return;
    const proposal = p();
    const permissionMode = props.permissionMode;
    busy.set(true);
    const chosen = await refreshDefault();
    if (scope.signal.aborted) return;
    busy.set(false);
    if (chosen && p() === proposal && !needsRevision())
      await submit({ kind: "approve", p: proposal, chosen, permissionMode });
  }
  function save() {
    const edited = edit();
    if (p().status !== "draft" || frozen() || !edited || staleEdit()) return;
    const next = { ...edited, leader_selection: null };
    if (!input(next)) {
      notice.set("Check the brief, unique Project IDs, full branch refs and evidence IDs.");
      return;
    }
    void submit({ kind: "edit", p: p(), input: next, id: crypto.randomUUID() });
  }
  async function reload() {
    if (busy()) return;
    busy.set(true);
    try {
      const prior = p(),
        next = await getProposal(prior.proposal_id, scope.signal);
      if (scope.signal.aborted) return;
      if (next.origin_request_id !== prior.origin_request_id || next.revision < prior.revision)
        throw new Error();
      p.set(next);
      if (next.status === "draft" && !uncertain()) await refreshDefault();
      // If an unresolved write is still not visible, its exact body must remain the only possible write.
      const op = uncertain();
      if (next.status === "approved" || (op && op.p.revision < next.revision)) uncertain.set(null);
      if (edit() && next.revision !== prior.revision) staleEdit.set(true);
      if (next.revision !== prior.revision) blocked.set(false);
      notice.set(
        next.status === "approved"
          ? "Approval is recorded. Open the existing Mission."
          : uncertain()
            ? "Not confirmed yet. Retry the same request."
            : "Review the current proposal.",
      );
    } catch (e) {
      if (!scope.signal.aborted) notice.set(printable(e));
    } finally {
      if (!scope.signal.aborted) busy.set(false);
    }
  }
  const openMission = () => {
    const id = p().mission_id;
    if (id) props.onOpenMission(id);
  };
  const approveDisabled = () => frozen() || blocked() || needsRevision() || !effective();
  const review = () => (
    <>
      <Review brief={p().brief} projects={p().projects} />
      <If when={p().status === "draft"}>
        <If when={!props.compact}>
          <Text class="text-sm font-medium text-foreground">
            {"Leader: " + selectionLabel(effective())}
          </Text>
        </If>
        <If
          when={edit()}
          else={
            <View class="flex-row flex-wrap gap-2">
              <ActionButton label="Revise proposal" disabled={frozen()} onPress={startEdit} />
              <If when={!props.compact}>
                <ActionButton
                  label={"Approve revision " + p().revision}
                  disabled={approveDisabled()}
                  onPress={approve}
                />
              </If>
            </View>
          }
        >
          {(d) => (
            <View class="gap-2">
              <If when={!frozen()}>
                <Editor value={d()} onChange={(v) => edit.set(v)} onSave={save} />
              </If>
              <If when={staleEdit()}>
                <ActionButton
                  label={"Keep edits against revision " + p().revision}
                  disabled={frozen()}
                  onPress={() => staleEdit.set(false)}
                />
              </If>
              <ActionButton
                label="Save revision"
                disabled={frozen() || staleEdit()}
                onPress={save}
              />
              <ActionButton
                label="Discard edits"
                disabled={frozen()}
                onPress={() => {
                  edit.set(null);
                  staleEdit.set(false);
                }}
              />
            </View>
          )}
        </If>
      </If>
    </>
  );
  const feedback = () => (
    <>
      <If when={p().status === "draft"}>
        <If when={!effective() && !!defaultNote()}>
          <Text class="text-xs text-muted-foreground">{defaultNote()}</Text>
        </If>
        <If when={needsRevision() && !edit()}>
          <Text class="text-xs text-muted-foreground">
            {props.compact
              ? "This proposal pins a different agent. Ask Captain for an updated proposal."
              : "Save a proposal revision to use the default agent."}
          </Text>
        </If>
        <If when={uncertain() || !props.compact}>
          <View class="flex-row flex-wrap gap-2">
            <If when={uncertain()}>
              {(op) => (
                <ActionButton
                  size={props.compact ? "compact" : undefined}
                  label="Retry same request"
                  disabled={busy()}
                  onPress={() => void submit(op())}
                />
              )}
            </If>
            <If when={!props.compact}>
              <ActionButton
                label="Reload proposal"
                disabled={busy()}
                onPress={() => void reload()}
              />
            </If>
          </View>
        </If>
      </If>
      <If when={!!notice()}>
        <Text class="text-xs text-muted-foreground">{notice()}</Text>
      </If>
    </>
  );
  if (props.compact) {
    return (
      <CompactProposal
        proposal={p()}
        onOpen={() =>
          props.onOpenDocument?.({
            id: p().proposal_id,
            title: p().brief.title,
            render: () => (
              <Scroll class="min-h-0 flex-1" testID="proposal-document">
                <View class="w-full max-w-[890px] self-center gap-3 p-4">
                  <Text class="text-base font-semibold text-foreground">{p().brief.title}</Text>
                  <Text class="text-xs text-muted-foreground">{"Revision " + p().revision}</Text>
                  <ChatMarkdown markdown={proposalMarkdown(p())} streaming={false} />
                </View>
              </Scroll>
            ),
          })
        }
        feedback={feedback()}
        actions={
          <If
            when={p().status === "draft"}
            else={<ActionButton size="compact" label="Open Mission" onPress={openMission} />}
          >
            <If when={!edit()}>
              <ActionButton
                size="compact"
                label="Create Mission"
                disabled={frozen() || blocked()}
                onPress={approve}
              />
            </If>
          </If>
        }
      />
    );
  }
  return (
    <TransitionCard
      title={p().brief.title}
      eyebrow={p().status === "approved" ? "Proposal approved" : "Mission proposal"}
      meta={"Revision " + p().revision}
    >
      {review()}
      <If when={p().status === "approved"}>
        <ActionButton label="Open Mission" onPress={openMission} />
      </If>
      {feedback()}
    </TransitionCard>
  );
}
