import { Scroll, Text, View, windowSize } from "nsh";
import { ActionButton } from "~/shared/ui/plan-controls";
import { recoveryFallback, recoveryLabel, type useWorkspaceRecovery } from "./useWorkspaceRecovery";

export function WorkspaceRecoveryNotice(props: { model: ReturnType<typeof useWorkspaceRecovery> }) {
  const r = props.model;
  const count = () => r.eligible().length;
  const receiptLabel = { resumed: "Recovery accepted", blocked: "Blocked", stale: "Stale" };
  return (
    <If when={r.visible()}>
      <View class="absolute right-3 top-[52px]">
        <If
          when={r.dismissed()}
          else={
            <View
              testID="workspace-recovery"
              class="gap-2 rounded-[9px] border border-workspace-outline bg-popover p-3"
              style={{ width: Math.min(336, Math.max(1, windowSize().width - 24)) }}
            >
              <Text class="text-sm font-semibold text-foreground" accessibilityLiveRegion="polite">
                {"Workspace recovery · " + count() + " eligible"}
              </Text>
              <If when={r.message()}>
                <Text class="text-xs text-muted-foreground" accessibilityLiveRegion="polite">
                  {r.message()}
                </Text>
              </If>
              <Scroll
                style={{ maxHeight: Math.max(60, Math.min(210, windowSize().height * 0.32)) }}
              >
                <View class="gap-1.5">
                  <Each of={r.lastResults()} key={(item) => item.mission_id}>
                    {(item) => (
                      <Text class="text-xs text-foreground" accessibilityLiveRegion="polite">
                        {recoveryLabel(item(), item().title) +
                          " · " +
                          receiptLabel[item().outcome] +
                          (item().reason ? ": " + item().reason : "")}
                      </Text>
                    )}
                  </Each>
                  <If when={r.pending() && !r.sending()}>
                    <Text class="text-xs text-muted-foreground">
                      {"Original request: " +
                        r.pending()?.items.length +
                        " targets. New items are not included."}
                    </Text>
                  </If>
                  <Each
                    of={r.sending() ? [] : (r.pending()?.items ?? [])}
                    key={(item) => item.mission_id}
                  >
                    {(item) => (
                      <Text class="text-xs text-muted-foreground">
                        {"Original target: " +
                          recoveryLabel(
                            item(),
                            r
                              .rows()
                              .find(
                                (row) =>
                                  row.scope === item().scope &&
                                  row.mission_id === item().mission_id &&
                                  row.attempt_id === item().attempt_id,
                              )?.title ?? recoveryFallback(item()),
                          )}
                      </Text>
                    )}
                  </Each>
                  <Each of={r.rows()} key={(item) => item.mission_id}>
                    {(item) => (
                      <Text class="text-xs text-foreground">
                        {recoveryLabel(item(), item().title) +
                          (item().state === "blocked" ? " · Blocked" : " · Eligible") +
                          (item().reason ? ": " + item().reason : "")}
                      </Text>
                    )}
                  </Each>
                  <If when={r.rows().length > 0 && !r.fresh() && !r.sending() && !r.pending()}>
                    <Text class="text-xs text-muted-foreground">
                      Showing the last confirmed list.
                    </Text>
                  </If>
                </View>
              </Scroll>
              <View class="flex-row items-center gap-2">
                <ActionButton
                  size="compact"
                  label={
                    r.sending() ? "Submitting…" : r.pending() ? "Retry same request" : "Resume All"
                  }
                  disabled={!r.canSubmit()}
                  onPress={() => void r.submit()}
                />
                <ActionButton
                  size="compact"
                  variant="secondary"
                  label="Dismiss"
                  onPress={() => r.dismissed.set(true)}
                />
              </View>
            </View>
          }
        >
          <ActionButton
            label="Show workspace recovery"
            size="compact"
            variant="secondary"
            onPress={() => r.dismissed.set(false)}
          />
        </If>
      </View>
    </If>
  );
}
