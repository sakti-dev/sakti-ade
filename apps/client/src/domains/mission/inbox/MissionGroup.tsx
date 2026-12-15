import { cleanup, colorScheme, Image, Text, View, windowSize, type ViewRef } from "nsh";
import { Button } from "nsh/base";
import theme from "~/theme.json";
import type { InboxMission } from "./inbox-model";
import type { useMissionPreview } from "./useMissionPreview";

type Preview = ReturnType<typeof useMissionPreview>;

const glyphs = {
  todo: "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0Z",
  in_progress: "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0ZM12 6a6 6 0 0 1 0 12V6Z",
  in_review: "M12 3 22 20H2ZM12 9v4M12 16v.5",
  done: "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0ZM8 12l3 3 5-6",
  archived: "M3 4h18v5H3zM5 9v11h14V9M10 13h4",
  open: "m6 9 6 6 6-6",
  closed: "m9 6 6 6-6 6",
};

function iconSource(icon: keyof typeof glyphs) {
  const colors = theme.cssVars[colorScheme()];
  const stroke =
    icon === "in_progress"
      ? colors.primary
      : icon === "in_review"
        ? colors.warning
        : icon === "done"
          ? colors.connected
          : colors["muted-foreground"];
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="${stroke}" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="${glyphs[icon]}"/></svg>`;
  return `data:image/svg+xml,${encodeURIComponent(svg)}`;
}

export function MissionGroup(props: {
  title: string;
  missions: InboxMission[];
  expanded: boolean;
  filtering: boolean;
  selected: string;
  preview: Preview;
  onToggle: () => void;
  onMission: (id: string) => void;
}) {
  return (
    <If when={props.missions.length > 0}>
      <View style={{ marginBottom: windowSize().height <= 830 ? 5 : 8 }}>
        <Button
          accessibilityLabel={props.title}
          expanded={props.expanded}
          disabled={props.filtering}
          class="flex-row items-center gap-1.5 rounded-md px-[7px] py-1.5 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
          onPress={props.onToggle}
        >
          <Image
            src={iconSource(props.expanded ? "open" : "closed")}
            fadeDuration={0}
            class="size-[13px] shrink-0"
          />
          <Text
            class="min-w-0 flex-1 text-xs text-muted-foreground"
            style={{ fontWeight: 550, lineHeight: 17.4 }}
          >
            {props.title}
          </Text>
          <Text class="shrink-0 text-[11px] text-muted-foreground">{props.missions.length}</Text>
        </Button>
        <If when={props.expanded}>
          <View class="gap-[3px]">
            <Each of={props.missions} key={(mission) => mission.mission_id}>
              {(mission) => (
                <MissionRow
                  card={mission()}
                  selected={props.selected === mission().mission_id}
                  preview={props.preview}
                  onPress={() => props.onMission(mission().mission_id)}
                />
              )}
            </Each>
          </View>
        </If>
      </View>
    </If>
  );
}

function MissionRow(props: {
  card: InboxMission;
  selected: boolean;
  preview: Preview;
  onPress: () => void;
}) {
  const titleSize = () => (windowSize().width <= 990 ? 12.5 : 13);
  const preview = props.preview;
  let row: ViewRef | undefined;
  const show = (fromKeyboard: boolean) => {
    if (row) preview.show(row, () => props.card, fromKeyboard);
  };
  const leave = () => {
    if (row) preview.scheduleClose(row);
  };
  cleanup(() => {
    if (row) preview.removeRow(row);
  });

  return (
    <View
      ref={(view) => {
        row = view;
      }}
      onMouseEnter={() => show(false)}
      onMouseLeave={leave}
      onFocusIn={() => show(true)}
      onFocusOut={leave}
    >
      <Button
        selected={props.selected}
        accessibilityLabel={props.card.title}
        class={
          "min-w-0 flex-row items-start gap-[9px] rounded-[7px] pl-[11px] pr-2.5 focus-visible:ring-2 focus-visible:ring-ring " +
          "motion-safe:transition-colors motion-safe:duration-[120ms] " +
          (props.selected ? "bg-captain-selected" : "hover:bg-muted")
        }
        style={{ paddingVertical: windowSize().height <= 830 ? 6 : 8 }}
        onPress={() => {
          preview.close();
          props.onPress();
        }}
      >
        <Image
          src={iconSource(props.card.column)}
          fadeDuration={0}
          class="mt-0.5 size-[15px] shrink-0"
        />
        <View class="min-w-0 flex-1 gap-0.5">
          <Text
            class="text-foreground"
            style={{
              fontSize: titleSize(),
              lineHeight: titleSize() * 1.45,
              fontWeight: props.selected ? 560 : 450,
              numberOfLines: 1,
            }}
          >
            {props.card.title}
          </Text>
          <If when={props.card.projects.length > 1}>
            <Text
              class={
                props.selected
                  ? "text-[11.5px] text-foreground"
                  : "text-[11.5px] text-muted-foreground"
              }
              style={{ lineHeight: 16.675, numberOfLines: 1 }}
            >
              {props.card.projects.map((project) => project.name).join(" · ")}
            </Text>
          </If>
          <If when={props.card.needs_attention}>
            <Text class="text-[11.5px] text-warning" style={{ lineHeight: 16.675 }}>
              {props.card.attentionLabel ?? "Needs attention"}
            </Text>
          </If>
        </View>
      </Button>
    </View>
  );
}
