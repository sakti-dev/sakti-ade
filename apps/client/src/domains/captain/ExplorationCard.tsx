import { cleanup, effect, signal, Text, View, type JSX } from "nsh";

import { explorationReader, type DetailState, type Exploration } from "./explorations-api";
import { ActionButton } from "~/shared/ui/plan-controls";

const statusLabel = {
  running: "Exploring",
  completed: "Completed",
  failed: "Failed",
  interrupted: "Interrupted",
} as const;
const failureLabel = {
  harness_unavailable: "The selected runtime is unavailable.",
  harness_auth_required: "The selected runtime needs authentication.",
  harness_failed: "The runtime couldn’t finish.",
  harness_timeout: "The runtime timed out.",
  reply_too_large: "The reply exceeded the size limit.",
  host_interrupted: "The Host stopped before the exploration finished.",
};

function failureReason(record: Exploration) {
  if (record.error_code === "project_unavailable") {
    const member = record.project_scope.find((p) => p.project_id === record.error_project_id);
    return `${member?.name ?? "A selected Project"} is unavailable.`;
  }
  return record.error_code ? failureLabel[record.error_code] : "";
}

// Plan owns the opener and the transcript. Only this mounted detail owns its
// read/timer, never a Plan submission. A recycled cell cannot publish stale data.
export function ExplorationCard(props: { explorationId: string }): JSX.Element {
  const detail = signal<DetailState>({ phase: "loading", record: null });
  let checkAgain = () => {};

  effect(() => {
    const id = props.explorationId;
    detail.set({ phase: "loading", record: null });
    const reader = explorationReader(id, (state) => detail.set(state));
    checkAgain = () => {
      void reader.refresh();
    };
    cleanup(reader.dispose);
    void reader.refresh();
  });

  return (
    <View class="gap-2 border-l border-border pl-3">
      <If when={detail().phase === "loading"}>
        <Text class="text-sm text-muted-foreground">Loading exploration…</Text>
      </If>
      <If when={detail().phase === "missing"}>
        <Text class="text-sm text-foreground">Exploration unavailable</Text>
      </If>
      <If when={detail().record}>
        {(current) => (
          <View class="gap-1">
            <Text class="text-sm font-semibold text-foreground">
              {statusLabel[current().status]}
            </Text>
            <Each of={current().project_scope} key={(project) => project.project_id}>
              {(project) => (
                <Text class="text-xs text-muted-foreground">
                  {`${project().name} · ${project().commit ?? "Revision not resolved"}`}
                </Text>
              )}
            </Each>
            <If when={!!current().findings_text}>
              <Text class="text-sm text-foreground">{current().findings_text}</Text>
            </If>
            <If when={!!current().error_code}>
              <Text class="text-sm text-destructive">{failureReason(current())}</Text>
            </If>
          </View>
        )}
      </If>
      <If when={detail().phase === "error"}>
        <View class="items-start gap-1">
          <Text class="text-sm text-destructive">Couldn’t refresh exploration.</Text>
          <ActionButton label="Check again" onPress={() => checkAgain()} />
        </View>
      </If>
    </View>
  );
}
