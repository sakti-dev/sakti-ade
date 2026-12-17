import { Image, Text, token, View, type JSX } from "nsh";
import { ActionButton } from "~/shared/ui/plan-controls";
import type { Proposal } from "../wire";

export function CompactProposal(props: {
  proposal: Proposal;
  onOpen: () => void;
  feedback: JSX.Element;
  actions: JSX.Element;
}) {
  const branches = () => [
    ...new Set(
      props.proposal.projects.map((project) => project.base_branch.replace(/^refs\/heads\//, "")),
    ),
  ];
  const branchLabel = () =>
    branches().length === 1 ? branches()[0] : branches().length + " base branches";
  return (
    <View class="my-1 min-w-0 gap-2.5 rounded-lg border border-border bg-card px-3.5 py-3">
      <View class="min-w-0 flex-row flex-wrap items-center gap-1.5">
        <View class="size-5 shrink-0 items-center justify-center rounded bg-primary/15">
          <Image
            accessible={false}
            class="size-3"
            src={
              "data:image/svg+xml," +
              encodeURIComponent(
                `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="${token("primary")}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M6 9v6m12-6a6 6 0 0 1-6 6H9"/><circle cx="6" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="6" r="3"/></svg>`,
              )
            }
          />
        </View>
        <Text class="min-w-0 shrink truncate text-xs font-semibold text-foreground">
          {props.proposal.brief.title}
        </Text>
        <If
          when={props.proposal.status === "approved"}
          else={<Text class="shrink-0 text-[11px] text-muted-foreground">Mission proposal</Text>}
        >
          <View class="shrink-0 flex-row items-center gap-1" testID="proposal-approved-status">
            <Text accessible={false} class="text-xs font-semibold text-connected">
              ✓
            </Text>
            <Text class="text-[11px] font-medium text-connected">Proposal approved</Text>
          </View>
        </If>
        <View class="min-w-0 flex-1" />
        <Text class="max-w-40 truncate rounded border border-border bg-secondary px-1.5 py-0.5 font-mono text-[11px] text-muted-foreground">
          {branchLabel()}
        </Text>
      </View>
      <View class="min-w-0 flex-row items-start justify-end gap-3">
        <Text
          class="min-w-0 flex-1 text-xs leading-relaxed text-muted-foreground"
          style={{ numberOfLines: 2 }}
        >
          {props.proposal.brief.objective}
        </Text>
        <View class="shrink-0">
          <ActionButton
            size="compact"
            variant="secondary"
            label="Open proposal"
            onPress={props.onOpen}
          />
        </View>
      </View>
      {props.feedback}
      <View class="min-w-0 flex-row flex-wrap items-center justify-between gap-2 border-t border-border pt-2">
        <Text class="min-w-0 flex-1 truncate text-[11px] text-muted-foreground">
          {props.proposal.projects.map((project) => project.name).join(" · ")}
        </Text>
        {props.actions}
      </View>
    </View>
  );
}
