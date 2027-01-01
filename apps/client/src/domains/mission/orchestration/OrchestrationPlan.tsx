import { computed, Text, View, type JSX } from "nsh";
import { ChoiceField } from "~/domains/agents/controls";
import { TransitionCard } from "~/domains/chat/components/TransitionCard";
import { ActionButton } from "~/shared/ui/plan-controls";
import { OrchestrationGraph } from "./OrchestrationGraph";
import {
  availableModes,
  isMode,
  modeLabel,
  omittedModeEntries,
  planNodes,
  type Mode,
  type OrchestrationSubmission,
} from "./wire";

export function OrchestrationPlan(props: {
  submission: OrchestrationSubmission;
  mode: Mode;
  approved: boolean;
  approvedMode: Mode | null;
  frozen: boolean;
  stale: boolean;
  busy: boolean;
  disabled: boolean;
  approvalBlocker?: string;
  verificationScript?: string;
  verificationDocument?: JSX.Element;
  projectName(id: string): string;
  onMode(mode: Mode): void;
  onApprove(): void;
}) {
  const modeItems = computed(() =>
    availableModes(props.submission).map((value) => ({ value, title: modeLabel[value] })),
  );
  const effectiveMode = computed<Mode>(() =>
    availableModes(props.submission).includes(props.mode) ? props.mode : "seq",
  );
  const omitted = computed(() => omittedModeEntries(props.submission));
  const nodes = computed(() => planNodes(props.submission, effectiveMode()));
  const settled = () => props.approved || props.frozen || props.stale;
  const lockedMode = () => (props.approved ? props.approvedMode : null);
  const message = () => {
    if (props.stale)
      return "The specification changed after this plan. Ask the Leader for a new plan.";
    if (props.approved) return "This plan is approved for Build.";
    if (props.frozen) return "This plan was not authorized for Build.";
    return props.approvalBlocker ?? "";
  };
  return (
    <View testID="orchestration-plan">
      <TransitionCard
        title={props.approved ? "Orchestration approved" : "Orchestration plan"}
        meta={"Revision " + props.submission.revision}
        actions={
          settled() ? undefined : (
            <ActionButton
              label={props.busy ? "Starting Build…" : "Approve & Start Build"}
              disabled={props.busy || props.disabled || !!props.approvalBlocker}
              onPress={props.onApprove}
            />
          )
        }
      >
        <View class="gap-2">
          <If
            when={lockedMode()}
            else={
              <ChoiceField
                label="Orchestration mode"
                items={modeItems()}
                value={effectiveMode()}
                disabled={props.busy || props.disabled || props.frozen}
                onChange={(value) => {
                  if (isMode(value)) props.onMode(value);
                }}
              />
            }
          >
            {(known) => (
              <Text class="text-xs text-muted-foreground">
                {"Orchestration mode · " + modeLabel[known()]}
              </Text>
            )}
          </If>
          <If when={omitted().length > 0}>
            <View class="gap-1">
              <Each of={omitted()} key={(entry) => entry.mode}>
                {(entry) => (
                  <Text class="text-xs text-muted-foreground">
                    {modeLabel[entry().mode] + " omitted · " + entry().reason}
                  </Text>
                )}
              </Each>
            </View>
          </If>
          <OrchestrationGraph nodes={nodes()} projectName={props.projectName} />
          {props.verificationDocument}
          <If
            when={
              effectiveMode() === "max" &&
              !props.verificationDocument &&
              !props.approvalBlocker &&
              props.verificationScript
            }
          >
            {(script) => (
              <Text class="text-xs text-muted-foreground">
                {"Contract Freeze check · " + script()}
              </Text>
            )}
          </If>
          <If when={message()}>
            {(line) => <Text class="text-xs text-muted-foreground">{line()}</Text>}
          </If>
        </View>
      </TransitionCard>
    </View>
  );
}
