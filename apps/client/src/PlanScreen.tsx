import { cleanup, createMotion, List, signal, Text, View } from "nsh";

import { loadPlan, submitTurn, type PlanTurn, type Submission } from "./plan-api";
import { ActionButton, MessageInput } from "./ui/plan-controls";

const pollMs = 500;
const maxBackoffMs = 8_000;
const enterMs = 240;

const turnFeedback = {
  harness_unavailable: "Vibe is unavailable. Install the managed harness, then send a new message.",
  harness_auth_required: "Set up Vibe in the Host’s dedicated profile, then send a new message.",
  harness_failed: "Vibe couldn’t finish the reply. You can send a new message.",
  harness_timeout: "Vibe took too long. You can send a new message.",
  reply_too_large: "The reply exceeded the limit. Try asking a narrower question.",
  host_interrupted: "The Host stopped before the reply finished. You can send a new message.",
} as const;

export function PlanScreen() {
  const entrance = createMotion({ enter: "fadeInUp", duration: enterMs });
  const turns = signal<PlanTurn[]>([]);
  const draft = signal("");
  const link = signal<"loading" | "online" | "reconnecting">("loading");
  const sending = signal(false);
  const notice = signal("");
  let uncertain: Submission | undefined;
  let active: AbortController | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let backoff = pollMs;
  let disposed = false;

  const running = () => turns().some((turn) => turn.status === "running");
  const canSend = () => link() === "online" && !running() && !sending() && !!draft().trim();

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
    if (draft() === input.text) draft.set("");
    notice.set("");
  }

  function applySnapshot(next: PlanTurn[]) {
    turns.set(next);
    const previous = uncertain;
    if (previous && next.some((turn) => turn.request_id === previous.request_id &&
                                     turn.user_text === previous.text)) {
      acknowledge(previous);
    }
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
    const retry = uncertain?.text === text ? uncertain : undefined;
    const controller = new AbortController();
    active = controller;
    sending.set(true);
    clearTimer();
    let refreshAfter = false;
    try {
      if (retry) {
        const snapshot = await loadPlan(controller.signal);
        if (active !== controller) return;
        applySnapshot(snapshot);
        if (!uncertain || running()) {
          if (running()) schedule(pollMs);
          return;
        }
        // An edit during reconciliation is a different submission.
        if (draft() !== text) return;
      }
      const input = retry ?? { request_id: crypto.randomUUID(), text };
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
  });
  void refresh();

  return (
    <View class="flex-1 bg-background pt-[env(safe-area-inset-top)] pr-[env(safe-area-inset-right)] pb-[env(safe-area-inset-bottom)] pl-[env(safe-area-inset-left)]" style={entrance.style}>
      <View class="h-10 flex-row items-center justify-between border-b border-border px-4">
        <Text class="text-base font-semibold text-foreground">Plan</Text>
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
                </View>
                <View class="gap-1">
                  <Text class="text-sm font-medium text-muted-foreground">Plan</Text>
                  <If when={!!turn().assistant_text}>
                    <Text class="text-sm text-foreground">{turn().assistant_text}</Text>
                  </If>
                  <If when={!!turn().error_code}>
                    <Text class="text-sm text-destructive">{turnFeedback[turn().error_code ?? "harness_failed"]}</Text>
                  </If>
                </View>
              </View>
            )}
          </List>
        </If>
      </View>
      <View class="gap-2 border-t border-border p-4">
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
