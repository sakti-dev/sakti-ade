import { Text, View } from "nsh";
import { inboxColumns, type InboxMission } from "./inbox-model";

export function MissionPreviewCard(props: { mission: InboxMission }) {
  const status = () =>
    props.mission.phase
      ? props.mission.phase.replace(/_/g, " ").replace(/\b\w/g, (letter) => letter.toUpperCase())
      : inboxColumns.find(([column]) => column === props.mission.column)?.[1];
  return (
    <View testID="mission-preview">
      <Text class="text-[13px] font-semibold text-foreground" style={{ lineHeight: 18.85 }}>
        {props.mission.title}
      </Text>
      <If when={props.mission.description}>
        <Text class="mt-1.5 text-xs text-muted-foreground">{props.mission.description}</Text>
      </If>
      <View class="mt-2.5 gap-[5px] border-t border-workspace-outline pt-2">
        <If when={props.mission.worktree}>
          <PreviewDetail label="Worktree" value={props.mission.worktree ?? ""} monospace />
        </If>
        <PreviewDetail label="Status" value={status() ?? ""} />
        <PreviewDetail
          label="Projects"
          value={props.mission.projects.map(({ name }) => name).join(" · ")}
        />
      </View>
    </View>
  );
}

function PreviewDetail(props: { label: string; value: string; monospace?: boolean }) {
  return (
    <View class="flex-row gap-3">
      <Text class="w-[55px] shrink-0 text-[11.5px] text-muted-foreground">{props.label}</Text>
      <Text
        class={
          "min-w-0 flex-1 text-[11.5px] text-foreground " + (props.monospace ? "font-mono" : "")
        }
      >
        {props.value}
      </Text>
    </View>
  );
}
