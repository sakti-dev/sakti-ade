import { cleanup, createMotion, List, signal, Text, View } from "nsh";

import { loadPlan, sameIds, sameTurn, submitTurn, type PlanTurn, type Submission } from "./plan-api";
import { ActionButton, MessageInput } from "./ui/plan-controls";

import { chooseProjectFolder } from "./project-picker";
import { listProjects, registerProject, scopeLimit, type Project } from "./projects-api";
import { ExplorationCard } from "./ExplorationCard";
import { ProjectScopeBar } from "./ProjectScopeBar";
import { MissionProposalList } from "./missions/MissionProposalList";

const pollMs = 500;
const maxBackoffMs = 8_000;
const enterMs = 240;

const turnFeedback = {
  harness_unavailable: "Vibe is unavailable. Install the managed harness, then send a new message.",
  harness_auth_required: "Set up Vibe in the Host’s dedicated profile, then send a new message.",
  harness_failed: "Vibe couldn’t finish the reply. You can send a new message.",
  harness_timeout: "Vibe took too long. You can send a new message.",
  reply_too_large: "The reply exceeded the limit. Try asking a narrower question.",
  project_unavailable: "A selected Project is unavailable.",
  host_interrupted: "The Host stopped before the reply finished. You can send a new message.",
} as const;

function failureText(turn: PlanTurn) {
  if (turn.error_code === "project_unavailable") {
    const project = turn.project_scope.find((entry) => entry.project_id === turn.error_project_id);
    return `${project?.name ?? "A selected Project"} is unavailable. Restore the checkout or change your selection and send again.`;
  }
  return turn.error_code ? turnFeedback[turn.error_code] : "";
}

export function PlanScreen(props: { onOpenSettings?: () => void; onOpenMission?: (id: string) => void } = {}) {
  const entrance = createMotion({ enter: "fadeInUp", duration: enterMs });
  const turns = signal<PlanTurn[]>([]);
  const draft = signal("");
  const openExploration = signal<string | null>(null);
  const projects = signal<Project[]>([]);
  const selected = signal<Project[]>([]);
  const projectBusy = signal(false);
  const registryStale = signal(false);
  const projectNotice = signal("");
  let projectRequest: AbortController | undefined;
  const selectedIds = () => selected().map((entry) => entry.project_id).sort();
  const link = signal<"loading" | "online" | "reconnecting">("loading");
  const sending = signal(false);
  const notice = signal("");
  let uncertain: Submission | undefined;
  let active: AbortController | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let backoff = pollMs;
  let disposed = false;

  const running = () => turns().some((turn) => turn.status === "running");
  const canSend = () => link() === "online" && !running() && !sending() && !!draft().trim() &&
    selected().every((entry) => projects().some((known) => known.project_id === entry.project_id));

  function changeScope(project: Project, checked: boolean) {
    const current = selected();
    if (!checked) selected.set(current.filter((entry) => entry.project_id !== project.project_id));
    else if (current.length < scopeLimit && !current.some((entry) => entry.project_id === project.project_id)) {
      selected.set([...current, project]);
    }
  }

  async function refreshProjects() {
    if (disposed || projectRequest) return;
    const controller = new AbortController();
    projectRequest = controller;
    projectBusy.set(true);
    try {
      const next = await listProjects(controller.signal);
      if (projectRequest !== controller) return;
      projects.set(next);
      if (registryStale()) projectNotice.set("");
      registryStale.set(false);
    } catch {
      if (projectRequest !== controller) return;
      registryStale.set(true);
      projectNotice.set("Couldn’t load Projects. Reload the list or chat without a selection.");
    } finally {
      if (projectRequest === controller) {
        projectRequest = undefined;
        projectBusy.set(false);
      }
    }
  }

  async function addProject() {
    if (disposed || projectRequest) return;
    const controller = new AbortController();
    projectRequest = controller;
    projectBusy.set(true);
    projectNotice.set("");
    try {
      const choice = await chooseProjectFolder();
      if (projectRequest !== controller || choice.status === "cancelled") return;
      if (choice.status !== "selected") {
        projectNotice.set(choice.status === "not_local" ? "Choose a local folder to add a Project." :
          choice.status === "busy" ? "A folder chooser is already open." : "Couldn’t open the folder chooser. Try Add Project again.");
        return;
      }
      projectNotice.set("Registering Project…");
      const result = await registerProject(choice.path, controller.signal);
      if (projectRequest !== controller) return;
      if ("project" in result) {
        const record = result.project;
        projects.set([...projects().filter((entry) => entry.project_id !== record.project_id), record]);
        projectNotice.set(result.existing ? `${record.name} is already registered.` : `Added ${record.name}.`);
      } else {
        projectNotice.set(result.code === "invalid_checkout" ? "Not a readable Git checkout with a commit. Choose another folder." :
          result.code === "invalid_request" ? "The Host needs an absolute local folder. Choose another folder." :
          "Project storage is unavailable. Try Add Project again.");
      }
    } catch {
      if (projectRequest === controller) {
        registryStale.set(true);
        projectNotice.set("Couldn’t confirm registration. Reload Projects before trying again.");
      }
    } finally {
      if (projectRequest === controller) {
        projectRequest = undefined;
        projectBusy.set(false);
      }
    }
  }

  function clearTimer() {
    if (timer !== undefined) clearTimeout(timer);
    timer = undefined;
  }

  function schedule(delay: number) {
    clearTimer();
    if (!disposed) timer = setTimeout(() => void refresh(), delay);
  }

  function acknowledge(input: Submission) {
    uncertain = undefined;
    if (draft() === input.text && sameIds(selectedIds(), input.project_ids ?? [])) draft.set("");
    notice.set("");
  }

  function applySnapshot(next: PlanTurn[]) {
    turns.set(next);
    const previous = uncertain;
    if (previous && next.some((turn) => sameTurn(previous, turn))) {
      acknowledge(previous);
    }
    if (link() === "reconnecting") void refreshProjects();
    link.set("online");
    backoff = pollMs;
  }

  function reconnect() {
    link.set("reconnecting");
    schedule(backoff);
    backoff = Math.min(backoff * 2, maxBackoffMs);
  }

  async function refresh() {
    if (disposed || active) return;
    const controller = new AbortController();
    active = controller;
    try {
      const snapshot = await loadPlan(controller.signal);
      if (active !== controller) return;
      applySnapshot(snapshot);
      if (running()) schedule(pollMs);
    } catch {
      if (active === controller) reconnect();
    } finally {
      if (active === controller) active = undefined;
    }
  }

  async function send() {
    if (disposed || active || !canSend()) return;
    const text = draft();
    const ids = selectedIds();
    const retry = uncertain?.text === text && sameIds(uncertain.project_ids ?? [], ids) ? uncertain : undefined;
    const controller = new AbortController();
    active = controller;
    sending.set(true);
    clearTimer();
    let refreshAfter = false;
    try {
      if (uncertain) {
        const snapshot = await loadPlan(controller.signal);
        if (active !== controller) return;
        applySnapshot(snapshot);
        if ((retry && !uncertain) || running()) {
          if (running()) schedule(pollMs);
          return;
        }
        // An edit during reconciliation is a different submission.
        if (draft() !== text || !sameIds(ids, selectedIds())) return;
      }
      const input = retry ?? { request_id: crypto.randomUUID(), text, ...(ids.length ? { project_ids: ids } : {}) };
      uncertain = input;
      const result = await submitTurn(input, controller.signal);
      if (active !== controller) return;
      if ("turn" in result) {
        const index = turns().findIndex((turn) => turn.request_id === result.turn.request_id);
        turns.set(index === -1 ? [...turns(), result.turn] :
          turns().map((turn, i) => i === index ? result.turn : turn));
        acknowledge(input);
        if (running()) schedule(pollMs);
      } else {
        switch (result.code) {
          case "turn_in_progress":
            notice.set("A reply is already in progress. Your draft is saved here.");
            refreshAfter = true;
            break;
          case "request_id_conflict":
            uncertain = undefined;
            notice.set("That message ID was already used. Check the transcript before sending again.");
            refreshAfter = true;
            break;
          case "request_too_large":
            uncertain = undefined;
            notice.set("Your message is too long. Shorten it to 8 KiB or less.");
            break;
          case "invalid_request":
            uncertain = undefined;
            notice.set("The Host rejected this message. Check your draft and try again.");
            break;
          case "unknown_project":
            uncertain = undefined;
            notice.set("A selected Project is no longer registered. Update your selection before sending.");
            void refreshProjects();
            break;
          case "store_unavailable":
            notice.set("Plan storage is temporarily unavailable. Your draft is saved here.");
            reconnect();
            break;
        }
      }
    } catch {
      if (active === controller) {
        notice.set("Couldn’t confirm delivery. Check the transcript before sending again.");
        reconnect();
      }
    } finally {
      if (active === controller) {
        active = undefined;
        sending.set(false);
        if (refreshAfter) void refresh();
      }
    }
  }

  cleanup(() => {
    disposed = true;
    clearTimer();
    const controller = active;
    active = undefined;
    controller?.abort();
    const pendingProject = projectRequest;
    projectRequest = undefined;
    pendingProject?.abort();
  });
  void refresh();
  void refreshProjects();

  return (
    <View class="flex-1 bg-background pt-[env(safe-area-inset-top)] pr-[env(safe-area-inset-right)] pb-[env(safe-area-inset-bottom)] pl-[env(safe-area-inset-left)]" style={entrance.style}>
      <View class="h-10 flex-row items-center justify-between border-b border-border px-4">
        <Text class="text-base font-semibold text-foreground">Plan</Text>
        <If when={props.onOpenSettings}>
          <ActionButton label="Agents" onPress={() => props.onOpenSettings?.()} />
        </If>
        <Text class="text-sm text-muted-foreground">
          {link() === "online" ? "Host connected" :
            link() === "loading" ? "Loading conversation…" : "Reconnecting to Host…"}
        </Text>
      </View>
      <View class="min-h-0 flex-1">
        <If when={turns().length === 0 && link() === "online"}>
          <View class="flex-1 items-center justify-center px-4">
            <Text class="text-sm text-muted-foreground">Start a conversation with Plan.</Text>
          </View>
        </If>
        <If when={turns().length > 0}>
          <List each={[...turns()].reverse()} inverted keyExtractor={(turn) => turn.request_id} estimatedItemSize={120} class="flex-1">
            {(turn) => (
              <View class="gap-3 border-b border-border px-4 py-4">
                <View class="gap-1">
                  <Text class="text-sm font-medium text-muted-foreground">You</Text>
                  <Text class="text-sm text-foreground">{turn().user_text}</Text>
                  <Each of={turn().project_scope} key={(project) => project.project_id}>
                    {(project) => (
                      <Text class="text-xs text-muted-foreground">
                        {`${project().name} · ${project().commit ?? "Revision not resolved"}`}
                      </Text>
                    )}
                  </Each>
                </View>
                <View class="gap-1">
                  <Text class="text-sm font-medium text-muted-foreground">Plan</Text>
                  <If when={!!turn().assistant_text}>
                    <Text class="text-sm text-foreground">{turn().assistant_text}</Text>
                  </If>
                  <If when={!!turn().error_code}>
                    <Text class="text-sm text-destructive">{failureText(turn())}</Text>
                  </If>
                  <If when={turn().status === "completed" && props.onOpenMission}>
                    <MissionProposalList originRequestId={turn().request_id} onOpenMission={(id) => props.onOpenMission?.(id)} />
                  </If>
                  <If when={turn().exploration_id}>
                    {(id) => (
                      <View class="gap-2">
                        <View class="items-start">
                          <ActionButton label={openExploration() === id() ? "Back" : "View exploration"}
                            onPress={() => openExploration.set(openExploration() === id() ? null : id())} />
                        </View>
                        <If when={openExploration() === id()}>
                          <ExplorationCard explorationId={id()} />
                        </If>
                      </View>
                    )}
                  </If>
                </View>
              </View>
            )}
          </List>
        </If>
      </View>
      <View class="gap-2 border-t border-border p-4">
        <ProjectScopeBar projects={projects()} selected={selected()} busy={projectBusy()}
          retry={registryStale()} feedback={projectNotice()} onSelect={changeScope}
          onAdd={() => void addProject()} onRefresh={() => void refreshProjects()} />
        <If when={running() || sending()}>
          <Text class="text-sm text-muted-foreground">{sending() ? "Sending…" : "Waiting for Plan…"}</Text>
        </If>
        <If when={!!notice()}>
          <Text class="text-sm text-muted-foreground">{notice()}</Text>
        </If>
        <View class="flex-row items-center gap-2">
          <MessageInput value={draft()} onChange={(value) => draft.set(value)} onSubmit={() => void send()} />
          <ActionButton label="Send" disabled={!canSend()} onPress={() => void send()} />
        </View>
      </View>
    </View>
  );
}
