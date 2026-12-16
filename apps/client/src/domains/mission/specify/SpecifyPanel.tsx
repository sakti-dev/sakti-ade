import { cleanup, effect, Scroll, signal, Text, untracked, View, type JSX } from "nsh";
import { Button, Input } from "nsh/base";
import type { AgentSelection } from "~/contracts/agent-selection";
import type {
  MissionConversation,
  MissionSpecification,
  MissionTurn,
  SpecificationContent,
  SpecificationRevision,
} from "~/contracts/specify";
import { TransitionCard } from "~/domains/chat/components/TransitionCard";
import { ChatComposer } from "~/domains/chat/components/ChatComposer";
import { SpecifyConversation, type ConversationTurn } from "./SpecifyConversation";
import type { Mission } from "../wire";
import { AgentPicker } from "~/domains/agents/AgentPicker";
import { selectionLabel } from "../review";
import { nonblank } from "../wire";
import { ActionButton } from "~/shared/ui/plan-controls";
import * as api from "./api";
import { active, isContent, KiB, sameContent, sameRevision, type Scope } from "./wire";

type Props = {
  missionId: string;
  readOnly: boolean;
  mission?: Mission | null;
  retryLeader?: () => void;
  retryUncertain?: boolean;
  retryBusy?: boolean;
  reloadVersion?: number;
  canLoadConversation?: boolean;
  onBuildReviewAvailable?: (available: boolean) => void;
  onReviewBuild?: () => void;
};
type Job = { label: string; perform: () => Promise<() => void> };
const blank = (): SpecificationContent => ({ markdown: "", projects: [] });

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
  const scope = signal<Scope | null>(null),
    chat = signal<MissionConversation | null>(null),
    spec = signal<MissionSpecification | null>(null);
  const tab = signal<"chat" | "spec">("chat"),
    pending = signal(""),
    uncertain = signal(false),
    issue = signal(""),
    loadError = signal("");
  const text = signal(""),
    chosen = signal<AgentSelection | null>(null),
    picker = signal(false);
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
  const locked = () => p.readOnly || scope()?.phase !== "specify";
  const blocked = () => locked() || !!pending() || uncertain() || !scope() || !chat() || !spec();
  const activeTurn = () => chat()?.turns.find(active);
  const canSend = () => !blocked() && !activeTurn() && nonblank(text(), 8 * KiB);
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
    p.onBuildReviewAvailable?.(!!next.current && next.approved_revision === next.current.revision);
  }
  async function refresh() {
    if (p.canLoadConversation === false || pending() || life.signal.aborted) return;
    stopTimer();
    const seq = ++generation,
      alive = () => !life.signal.aborted && seq === generation;
    try {
      const m = await api.scopeFor(id, life.signal);
      if (!alive()) return;
      if (scope() && scope()!.conversation_id !== m.conversation_id) throw new Error();
      const [c, v] = await Promise.all([
        api.conversation(m, life.signal),
        api.specification(m, life.signal),
      ]);
      if (!alive()) return;
      scope.set(m);
      adopt(v);
      chat.set(c);
      loadError.set("");
      backoff = 1000;
    } catch (e) {
      if (!alive()) return;
      loadError.set(
        e instanceof api.SpecifyError
          ? "Cannot refresh: " + e.code
          : "Could not verify the latest Host state. Reload to try again.",
      );
      backoff = Math.min(10000, backoff * 2);
    } finally {
      if (alive()) schedule(loadError() ? backoff : activeTurn() ? 750 : 5000);
    }
  }
  async function attempt() {
    const op = job;
    if (!op || life.signal.aborted || pending() || locked()) return;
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
      if (e instanceof api.SpecifyError && e.code !== "store_unavailable") {
        job = null;
        if (e.current) {
          adopt(e.current);
          conflict.set(true);
          older.set(null);
        }
        issue.set(
          e.current
            ? "The specification changed. Review the current text before continuing."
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
    job = { label, perform };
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
  function send() {
    if (!canSend()) return;
    const m = scope()!,
      payload = { request_id: crypto.randomUUID(), text: text(), selection: chosen() };
    start("Sending message…", async () => {
      const turn = await api.submit(m, payload, life.signal);
      return () => {
        confirmTurn(turn);
        text.set("");
        chosen.set(null);
        picker.set(false);
      };
    });
  }
  function cancel() {
    const target = activeTurn(),
      m = scope();
    if (!target || target.origin !== "message" || !m) return;
    const payload = { request_id: crypto.randomUUID(), expected_turn_id: target.turn_id };
    start("Cancelling turn…", async () => {
      const t = await api.cancel(m, payload, life.signal);
      return () => confirmTurn(t);
    });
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
  const turns = (): ConversationTurn[] => {
    const conversation = chat();
    if (conversation) return conversation.turns;
    const mission = p.mission;
    if (!mission) return [];
    return [
      {
        ...mission.leader_attempt,
        turn_id: mission.leader_attempt.attempt_id,
        origin: "approval",
        user_text: mission.brief.objective,
      },
    ];
  };
  const canRetryLeader = () => {
    const status = p.mission?.leader_attempt.status;
    const current = chat()?.turns.find((turn) => turn.origin === "approval");
    return (
      !!p.retryLeader &&
      (status === "failed" || status === "interrupted") &&
      (!current || current.status === "failed" || current.status === "interrupted")
    );
  };
  const tabClass = (selected: boolean) =>
    "min-h-8 justify-center rounded-t-lg px-3 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring " +
    "motion-safe:transition-colors motion-safe:duration-150 " +
    (selected ? "bg-card border-t border-primary" : "");
  effect(() => {
    void p.reloadVersion;
    if (p.canLoadConversation !== false) untracked(() => void refresh());
  });
  return (
    <View class="min-h-0 flex-1">
      <View class="flex-row items-center border-b border-border px-1">
        <Button
          selected={tab() === "chat"}
          class={tabClass(tab() === "chat")}
          onPress={() => tab.set("chat")}
        >
          <Text class="text-xs text-foreground">Conversation</Text>
        </Button>
        <Button
          selected={tab() === "spec"}
          class={tabClass(tab() === "spec")}
          onPress={() => tab.set("spec")}
        >
          <Text class="text-xs text-foreground">Specification</Text>
        </Button>
        <If when={p.reloadVersion === undefined}>
          <View class="ml-auto flex-row items-center gap-2 px-2">
            <ActionButton
              variant="secondary"
              label="Reload Specify"
              disabled={!!pending()}
              onPress={() => void refresh()}
            />
          </View>
        </If>
      </View>
      <If when={!scope() && !loadError() && !p.mission}>
        <Text class="px-4 pt-3 text-sm text-muted-foreground">Loading Specify…</Text>
      </If>
      <If when={loadError() || pending() || issue()}>
        {(msg) => <Text class="px-4 pt-2 text-xs text-muted-foreground">{msg()}</Text>}
      </If>
      <If when={uncertain()}>
        <View class="items-start px-4 pt-2">
          <ActionButton
            variant="secondary"
            label="Retry same request"
            disabled={locked() || !!pending()}
            onPress={() => void attempt()}
          />
        </View>
      </If>
      <If when={scope() && locked() && tab() === "chat"}>
        <Text class="px-4 pt-2 text-xs text-muted-foreground">
          Read-only · Specify changes are unavailable.
        </Text>
      </If>
      <View class={tab() === "chat" ? "min-h-0 flex-1" : "hidden"}>
        <SpecifyConversation
          turns={turns()}
          retry={canRetryLeader() ? p.retryLeader : undefined}
          retryBusy={p.retryBusy}
          retryLabel={p.retryUncertain ? "Resend same retry" : "Retry Leader turn"}
          checkpoint={
            <If when={cur() && !locked()}>
              <TransitionCard
                title={
                  spec()?.approved_revision === head()
                    ? "Specification approved"
                    : "Specification ready"
                }
                meta={"Revision " + head()}
                actions={
                  <>
                    <ActionButton
                      variant="secondary"
                      label="Open spec"
                      onPress={() => tab.set("spec")}
                    />
                    <If when={spec()?.approved_revision === head() && p.onReviewBuild}>
                      <ActionButton label="Review Build" onPress={() => p.onReviewBuild?.()} />
                    </If>
                  </>
                }
              />
            </If>
          }
          showComposer={!!chat() && !locked()}
          composer={
            <View class="gap-2">
              <If when={picker() && !blocked()}>
                <View class="gap-2 rounded-xl border border-border bg-card p-3">
                  <AgentPicker
                    value={chosen() ?? chat()?.default_selection ?? null}
                    onChange={(s) => {
                      if (!blocked()) chosen.set(s);
                    }}
                  />
                  <If when={chosen()}>
                    <View class="items-start">
                      <ActionButton
                        variant="secondary"
                        label="Use conversation selection"
                        onPress={() => chosen.set(null)}
                      />
                    </View>
                  </If>
                </View>
              </If>
              <If when={activeTurn()?.origin === "message"}>
                <View class="items-end">
                  <ActionButton
                    variant="secondary"
                    label="Cancel active turn"
                    disabled={blocked()}
                    onPress={cancel}
                  />
                </View>
              </If>
              <If when={chat()?.turns.at(-1)}>
                {(last) => (
                  <If when={last().origin === "message" && !!last().error_code}>
                    <View class="items-end">
                      <ActionButton
                        variant="secondary"
                        label="Copy last message to composer"
                        disabled={blocked() || !!text()}
                        onPress={() => {
                          text.set(last().user_text);
                          chosen.set(last().selection);
                        }}
                      />
                    </View>
                  </If>
                )}
              </If>
              <ChatComposer
                inputId="specify-message"
                label="Message Specify"
                placeholder="Message Specify"
                sendLabel="Send message"
                showTools={false}
                disabled={blocked()}
                value={text()}
                canSend={canSend()}
                onChange={text.set}
                onSend={send}
                modelPicker={
                  <Button
                    accessibilityLabel={picker() ? "Close agent picker" : "Change message agent"}
                    disabled={blocked()}
                    class="max-w-[240px] rounded-md px-2 py-1 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
                    onPress={() => picker.set(!picker())}
                  >
                    <Text class="text-xs text-muted-foreground">
                      {selectionLabel(chosen() ?? chat()?.default_selection ?? null, true)}
                    </Text>
                  </Button>
                }
              />
            </View>
          }
        />
      </View>
      <If when={tab() === "spec" ? spec() : null}>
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
          onBuildReviewAvailable={p.onBuildReviewAvailable}
          onReviewBuild={p.onReviewBuild}
          mission={p.mission}
          reloadVersion={p.reloadVersion}
          canLoadConversation={p.canLoadConversation}
          retryLeader={p.retryLeader}
          retryUncertain={p.retryUncertain}
          retryBusy={p.retryBusy}
        />
      )}
    </Each>
  );
}
