import { cleanup, signal, Text, View, type JSX } from "nsh";
import { ActionButton } from "~/shared/ui/plan-controls";
import { approveProposal, getProposal, listProposals, reviseProposal, ServiceError } from "../api";
import { defaultLeader } from "./default-leader";
import { MissionPicker } from "./agent-picker";
import { Editor, Review, selectionLabel } from "../review";
import {
  input,
  sameSelection,
  selection,
  type AgentSelection,
  type Proposal,
  type ProposalInput,
} from "../wire";

type Props = { originRequestId: string; onOpenMission(id: string): void };
type Edit = { p: Proposal; input: ProposalInput; id: string; kind: "edit" };
type Approval = { p: Proposal; chosen: AgentSelection; kind: "approve" };
const printable = (e: unknown) =>
  e instanceof ServiceError ? e.code : "Invalid or unavailable Host response";
function draftOf(p: Proposal): ProposalInput {
  return {
    brief: p.brief,
    projects: p.projects.map(({ project_id, base_branch }) => ({ project_id, base_branch })),
    leader_selection: p.leader_selection,
  };
}
function ProposalCard(props: { initial: Proposal; onOpenMission(id: string): void }) {
  const initial = props.initial;
  const p = signal(initial),
    choice = signal<AgentSelection | null>(initial.leader_selection);
  const suggested = signal<AgentSelection | null>(null),
    defaultNote = signal("");
  const edit = signal<ProposalInput | null>(null),
    blocked = signal(false),
    staleEdit = signal(false);
  const busy = signal(false),
    uncertain = signal<Edit | Approval | null>(null),
    notice = signal("");
  let pickedHere = false;
  const scope = new AbortController();
  cleanup(() => scope.abort());
  if (initial.status === "draft")
    void defaultLeader(scope.signal).then(
      (v) => {
        if (!scope.signal.aborted) suggested.set(v);
      },
      () => {
        if (!scope.signal.aborted)
          defaultNote.set("Could not load the default. Choose a Leader explicitly.");
      },
    );
  const effective = () => choice() ?? suggested();
  const frozen = () => busy() || !!uncertain();
  const needsRevision = () =>
    !sameSelection(p().leader_selection, choice()) && p().leader_selection !== null;
  function startEdit() {
    if (!frozen() && p().status === "draft")
      edit.set({ ...draftOf(p()), leader_selection: choice() });
  }
  async function submit(op: Approval | Edit) {
    if (busy() || scope.signal.aborted) return;
    busy.set(true);
    notice.set("");
    try {
      if (op.kind === "approve") {
        const result = await approveProposal(op.p, op.chosen, scope.signal);
        if (scope.signal.aborted) return;
        uncertain.set(null);
        p.set(result.proposal);
        props.onOpenMission(result.mission.mission_id);
      } else {
        const next = await reviseProposal(op.p, op.input, op.id, scope.signal);
        if (scope.signal.aborted) return;
        p.set(next);
        edit.set(null);
        pickedHere = false;
        choice.set(next.leader_selection);
        blocked.set(false);
        staleEdit.set(false);
        uncertain.set(null);
        notice.set("Revision saved. Review the resolved commits before approving.");
      }
    } catch (e) {
      if (scope.signal.aborted) return;
      if (!(e instanceof ServiceError)) {
        uncertain.set(op);
        notice.set("Response not confirmed. Retry the same request or reload the proposal.");
        return;
      }
      uncertain.set(null);
      const d = e.detail;
      if (d) {
        p.set(d.proposal);
        blocked.set(d.code === "base_changed");
        staleEdit.set(!!edit() && op.p.revision !== d.proposal.revision);
        if (!edit() && !pickedHere) choice.set(d.proposal.leader_selection);
        notice.set(
          d.code === "base_changed"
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
      } else notice.set("Request rejected: " + e.code + ". Review or reload the proposal.");
    } finally {
      if (!scope.signal.aborted) busy.set(false);
    }
  }
  function approve() {
    const s = effective();
    if (p().status !== "draft" || frozen() || edit() || blocked() || needsRevision() || !s) return;
    void submit({ kind: "approve", p: p(), chosen: s });
  }
  function save() {
    const edited = edit();
    if (p().status !== "draft" || frozen() || !edited || staleEdit()) return;
    const next = { ...edited, leader_selection: choice() };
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
      // If an unresolved write is still not visible, its exact body must remain the only possible write.
      const op = uncertain();
      if (next.status === "approved" || (op && op.p.revision < next.revision)) uncertain.set(null);
      if (!edit() && !uncertain() && !pickedHere) choice.set(next.leader_selection);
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
  return (
    <View class="gap-3 rounded-(--radius) border border-border bg-card p-3">
      <Text class="text-sm font-medium text-muted-foreground">
        {"Mission proposal · revision " + p().revision + " · " + p().status}
      </Text>
      <Review brief={p().brief} projects={p().projects} />
      <If
        when={p().status === "draft"}
        else={
          <ActionButton
            label="Open Mission"
            onPress={() => {
              const id = p().mission_id;
              if (id) props.onOpenMission(id);
            }}
          />
        }
      >
        <Text class="text-sm font-medium text-foreground">
          {"Leader: " + selectionLabel(effective())}
        </Text>
        <If when={!choice() && !!defaultNote()}>
          <Text class="text-sm text-muted-foreground">{defaultNote()}</Text>
        </If>
        <If when={!frozen()}>
          <MissionPicker
            value={choice()}
            onChange={(s) => {
              if (!frozen() && (s === null || selection(s))) {
                pickedHere = true;
                choice.set(s);
              }
            }}
          />
        </If>
        <If
          when={edit()}
          else={
            <View class="flex-row flex-wrap gap-2">
              <ActionButton label="Revise proposal" disabled={frozen()} onPress={startEdit} />
              <ActionButton
                label={"Approve revision " + p().revision}
                disabled={frozen() || blocked() || needsRevision() || !effective()}
                onPress={approve}
              />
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
                  pickedHere = false;
                  choice.set(p().leader_selection);
                }}
              />
            </View>
          )}
        </If>
        <If when={needsRevision() && !edit()}>
          <Text class="text-sm text-muted-foreground">
            Save the Leader change as a revision before approving.
          </Text>
        </If>
        <If when={uncertain()}>
          {(op) => (
            <ActionButton
              label="Retry same request"
              disabled={busy()}
              onPress={() => void submit(op())}
            />
          )}
        </If>
        <ActionButton label="Reload proposal" disabled={busy()} onPress={() => void reload()} />
      </If>
      <If when={!!notice()}>
        <Text class="text-sm text-foreground">{notice()}</Text>
      </If>
    </View>
  );
}
function OriginList(props: Props) {
  const origin = props.originRequestId,
    scope = new AbortController(),
    rows = signal<Proposal[]>([]),
    next = signal<string | null>(null);
  const busy = signal(false),
    notice = signal(""),
    seen = new Set<string>();
  let timer: ReturnType<typeof setTimeout> | undefined;
  let emptyPolls = 0;
  cleanup(() => {
    scope.abort();
    if (timer !== undefined) clearTimeout(timer);
  });
  async function load() {
    if (busy() || scope.signal.aborted) return;
    busy.set(true);
    notice.set("");
    try {
      const page = await listProposals(origin, scope.signal, next() ?? undefined);
      if (scope.signal.aborted) return;
      if (
        (page.next && seen.has(page.next)) ||
        page.rows.some((p) => rows().some((r) => r.proposal_id === p.proposal_id))
      )
        throw new Error();
      if (page.next) seen.add(page.next);
      rows.set([...rows(), ...page.rows]);
      next.set(page.next);
      if (!rows().length) notice.set("No Mission proposal yet.");
    } catch (e) {
      if (!scope.signal.aborted) notice.set(printable(e));
    } finally {
      if (!scope.signal.aborted) {
        busy.set(false);
        // Proposal preparation is asynchronous after the Plan reply completes.
        if (!rows().length && notice() === "No Mission proposal yet." && emptyPolls++ < 360) {
          timer = setTimeout(() => {
            timer = undefined;
            void load();
          }, 500);
        }
      }
    }
  }
  void load();
  return (
    <View class="gap-2">
      <Each of={rows()} key={(p) => p.proposal_id}>
        {(p) => <ProposalCard initial={p()} onOpenMission={props.onOpenMission} />}
      </Each>
      <If when={!!notice()}>
        <Text class="text-sm text-muted-foreground">{notice()}</Text>
      </If>
      <If when={!rows().length || next() !== null}>
        <ActionButton
          label={rows().length ? "More proposals" : "Check for proposals"}
          disabled={busy()}
          onPress={() => void load()}
        />
      </If>
    </View>
  );
}
export function MissionProposalList(props: Props): JSX.Element {
  // Identity changes dispose the entire old request tree, even in a recycled Plan row.
  return (
    <Each of={[props.originRequestId]} key={(id) => id}>
      {(id) => <OriginList originRequestId={id()} onOpenMission={props.onOpenMission} />}
    </Each>
  );
}
