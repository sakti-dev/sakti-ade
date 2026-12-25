import { computed, Text, View, type JSX } from "nsh";
import { ChoiceField } from "~/domains/agents/controls";
import { TransitionCard } from "~/domains/chat/components/TransitionCard";
import { ActionButton } from "~/shared/ui/plan-controls";
import { OrchestrationGraph } from "./OrchestrationGraph";
import {
  isMode,
  modeLabel,
  modes,
  planNodes,
  type Mode,
  type OrchestrationSubmission,
} from "./wire";

const items = modes.map((value) => ({ value, title: modeLabel[value] }));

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
  const nodes = computed(() => planNodes(props.submission, props.mode));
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
                items={items}
                value={props.mode}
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
          <OrchestrationGraph nodes={nodes()} projectName={props.projectName} />
          {props.verificationDocument}
          <If
            when={
              props.mode === "max" &&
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
