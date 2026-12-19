import { cleanup, signal, Text } from "nsh";
import type { ChatDocument } from "~/domains/chat/components/ExploreRunTabs";
import { TransitionCard } from "~/domains/chat/components/TransitionCard";
import { ChangesCard } from "~/domains/repository/changes/ChangesCard";
import { useMissionGit } from "~/domains/repository/mission-git/useMissionGit";
import { hostOrigin } from "~/shared/host/host-connection";
import { ActionButton } from "~/shared/ui/plan-controls";
import { record, uuid } from "../wire";

const states = [
  "awaiting_approval",
  "running",
  "waiting",
  "queued",
  "done",
  "needs_attention",
] as const;
type Review = { id: string; state: (typeof states)[number] };

export function MissionReview(props: {
  missionId: string;
  onChanged: () => void;
  onOpenDocument: (document: ChatDocument) => void;
}) {
  const url = hostOrigin + "/v1/missions/" + props.missionId + "/merge";
  const review = signal<Review | null>(null);
  const issue = signal("");
  const loadFailed = signal(false);
  const busy = signal(false);
  const life = new AbortController();
  let timer: ReturnType<typeof setTimeout> | undefined;
  let request: { review_id: string; request_id: string } | undefined;
  const git = useMissionGit(
    () => props.missionId,
    () => !!review(),
    () => {
      const current = review();
      return current ? { key: "review", id: current.id } : undefined;
    },
  );

  cleanup(() => {
    life.abort();
    clearTimeout(timer);
  });

  async function refresh() {
    try {
      const response = await fetch(url, {
        cache: "no-store",
        signal: AbortSignal.any([life.signal, AbortSignal.timeout(5000)]),
      });
      const data: unknown = response.ok ? await response.json() : null;
      if (!record(data) || typeof data.state !== "string") throw new Error("Invalid review");
      if (data.state === "waiting" || data.state === "done") {
        review.set(null);
        props.onChanged();
      } else {
        const state = states.find((state) => state === data.state);
        if (!state || !uuid(data.review_id)) throw new Error("Invalid review");
        review.set({ id: data.review_id, state });
      }
      loadFailed.set(false);
    } catch {
      if (!life.signal.aborted) loadFailed.set(true);
    }
  }
  async function poll() {
    await refresh();
    if (!life.signal.aborted) timer = setTimeout(() => void poll(), 3000);
  }
  void poll();

  const unavailable = () => git.current()?.projects.some((project) => project.status !== "ready");
  const canMerge = () =>
    review()?.state === "awaiting_approval" &&
    !loadFailed() &&
    !!git.current() &&
    !unavailable() &&
    !git.error() &&
    !busy();

  async function merge() {
    const current = review();
    if (!current || !canMerge()) return;
    if (request?.review_id !== current.id) {
      request = { review_id: current.id, request_id: crypto.randomUUID() };
    }
    busy.set(true);
    issue.set("");
    try {
      const response = await fetch(url, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(request),
        signal: AbortSignal.any([life.signal, AbortSignal.timeout(10000)]),
      });
      if (!response.ok) throw new Error("Merge rejected");
      if (review()?.id === current.id) review.set({ ...current, state: "running" });
      props.onChanged();
    } catch {
      await refresh();
      if (!life.signal.aborted)
        issue.set("Could not confirm the merge request. Check the review status before retrying.");
    } finally {
      if (!life.signal.aborted) busy.set(false);
    }
  }

  return (
    <>
      <If when={review()}>
        {(candidate) => (
          <>
            <ChangesCard
              id={"review:" + candidate().id}
              projects={git.current()?.projects ?? []}
              incomplete={
                git.current()?.incomplete ||
                git
                  .current()
                  ?.projects.some((project) => project.incomplete || project.status !== "ready")
              }
              onOpenDocument={props.onOpenDocument}
            />
            <TransitionCard
              title="Mission review"
              description={
                candidate().state === "awaiting_approval"
                  ? git.error() || unavailable()
                    ? "Could not load the verified changes."
                    : !git.current()
                      ? "Loading verified changes…"
                      : "Review the verified changes before merging."
                  : candidate().state === "queued" || candidate().state === "running"
                    ? "Merging reviewed changes…"
                    : "The merge needs attention."
              }
              actions={
                <If when={candidate().state === "awaiting_approval"}>
                  <ActionButton
                    label="Merge changes"
                    disabled={!canMerge()}
                    onPress={() => void merge()}
                  />
                </If>
              }
            />
          </>
        )}
      </If>
      <If when={issue() || loadFailed()}>
        <Text class="text-xs text-destructive" accessibilityLiveRegion="polite">
          {issue() || "Could not load Mission review."}
        </Text>
      </If>
    </>
  );
}
