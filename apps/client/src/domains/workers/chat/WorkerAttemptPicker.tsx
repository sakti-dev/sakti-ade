import { cleanup, signal, Text, View } from "nsh";
import { ActionButton } from "~/shared/ui/plan-controls";
import { loadAttempts } from "./api";
import type { AttemptEntry, WorkerTarget } from "./wire";

export function WorkerAttemptPicker(props: {
  target: Omit<WorkerTarget, "attempt">;
  selected: string | null;
  onOpen(attempt: string): void;
}) {
  const owner = new AbortController();
  cleanup(() => owner.abort());
  const open = signal(false);
  const current = signal<AttemptEntry | null>(null);
  const previous = signal<AttemptEntry[]>([]);
  const next = signal<string | null>(null);
  const pending = signal(false);
  const error = signal("");
  async function load(cursor?: string) {
    if (pending() || owner.signal.aborted) return;
    pending.set(true);
    error.set("");
    try {
      const page = await loadAttempts(props.target, owner.signal, cursor);
      if (owner.signal.aborted) return;
      const all = new Map((cursor ? previous() : []).map((entry) => [entry.attempt_id, entry]));
      for (const row of page.previous) all.set(row.attempt_id, row);
      if (page.current) all.delete(page.current.attempt_id);
      current.set(page.current);
      previous.set([...all.values()]);
      next.set(page.next);
    } catch {
      if (!owner.signal.aborted) error.set("Could not load attempt history.");
    } finally {
      if (!owner.signal.aborted) pending.set(false);
    }
  }
  const status = (entry: AttemptEntry) =>
    (entry.worker_state ?? entry.preparation_state ?? "recorded").replaceAll("_", " ");
  return (
    <View class="gap-2 border-b border-workspace-outline px-4 py-2">
      <View class="items-end">
        <ActionButton
          label={open() ? "Hide attempts" : "Attempts"}
          variant="secondary"
          onPress={() => {
            open.update((value) => !value);
            if (open()) void load();
          }}
        />
      </View>
      <If when={open()}>
        <View class="flex-row flex-wrap gap-2">
          <If when={current()}>
            {(entry) => (
              <ActionButton
                label={"Current attempt · " + status(entry())}
                variant="secondary"
                disabled={entry().attempt_id === props.selected}
                onPress={() => props.onOpen(entry().attempt_id)}
              />
            )}
          </If>
          <Each of={previous()} key={(entry) => entry.attempt_id}>
            {(entry, index) => (
              <ActionButton
                label={"Previous attempt " + (index() + 1) + " · " + status(entry())}
                variant="secondary"
                disabled={entry().attempt_id === props.selected}
                onPress={() => props.onOpen(entry().attempt_id)}
              />
            )}
          </Each>
          <If when={next()}>
            {(cursor) => (
              <ActionButton
                label="More attempts"
                variant="secondary"
                disabled={pending()}
                onPress={() => void load(cursor())}
              />
            )}
          </If>
          <If when={!!error()}>
            <Text class="text-xs text-muted-foreground">{error()}</Text>
            <ActionButton
              label="Reload attempts"
              variant="secondary"
              disabled={pending()}
              onPress={() => void load()}
            />
          </If>
          <If when={!pending() && !error() && !current() && !previous().length}>
            <Text class="text-xs text-muted-foreground">No attempts recorded.</Text>
          </If>
        </View>
      </If>
    </View>
  );
}
