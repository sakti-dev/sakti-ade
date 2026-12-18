import { effect, Scroll, signal, Text, untracked, View, type JSX, type ViewRef } from "nsh";
import { inboxInset, workspaceSidebarWidth } from "~/domains/workspace/workspace-layout";
import { inboxColumns, type InboxColumn, type InboxMission } from "./inbox-model";
import { useMissionInbox } from "./useMissionInbox";
import { CaptainButton } from "./CaptainButton";
import { SearchField } from "~/shared/ui/SearchField";
import { MissionGroup } from "./MissionGroup";

const [archiveKey, archiveTitle] = inboxColumns[inboxColumns.length - 1];
const activeColumns = inboxColumns.slice(0, -1);

export function MissionInbox(props: {
  selected: string;
  onCaptain: () => void;
  onMission: (id: string) => void;
  searchRef: (node: ViewRef) => void;
  sampleMissions?: readonly InboxMission[];
  visible?: boolean;
  headerAction?: JSX.Element;
}) {
  const inbox = useMissionInbox(props.sampleMissions);
  const preview = signal<string | null>(null);
  const closePreview = () => {
    if (preview() !== null) preview.set(null);
  };
  effect(() => {
    if (props.visible === false) untracked(closePreview);
  });
  const collapsed = signal<ReadonlySet<InboxColumn>>(new Set(["done", "archived"]));
  const filtering = () => !!inbox.query().trim();
  const missionsFor = (column: InboxColumn) =>
    inbox.visibleCards().filter((card) => card.column === column);

  function toggle(column: InboxColumn) {
    const next = new Set(collapsed());
    if (next.has(column)) next.delete(column);
    else next.add(column);
    collapsed.set(next);
  }

  function group(column: () => InboxColumn, title: () => string) {
    return (
      <MissionGroup
        title={title()}
        missions={missionsFor(column())}
        preview={preview}
        expanded={filtering() || !collapsed().has(column())}
        filtering={filtering()}
        selected={props.selected}
        onToggle={() => toggle(column())}
        onMission={props.onMission}
      />
    );
  }
  return (
    <View
      class={props.visible === false ? "hidden" : "min-h-0 shrink-0 bg-sidebar"}
      style={{ width: workspaceSidebarWidth(), paddingLeft: inboxInset, paddingRight: inboxInset }}
    >
      <View class="h-9 flex-row items-center justify-between px-[3px]">
        <Text
          testID="inbox-heading"
          class="text-foreground"
          style={{ fontSize: 13, fontWeight: 620 }}
        >
          Inbox
        </Text>
        {props.headerAction}
      </View>
      <View class="mb-3 mt-1">
        <CaptainButton selected={!props.selected} onPress={props.onCaptain} />
      </View>
      <SearchField
        label="Search Missions"
        inputRef={props.searchRef}
        value={inbox.query()}
        onChange={inbox.query.set}
      />
      <Scroll class="mt-[9px] min-h-0 flex-1" onScroll={closePreview}>
        <View>
          <Each of={activeColumns} key={([key]) => key}>
            {(column) =>
              group(
                () => column()[0],
                () => column()[1],
              )
            }
          </Each>
          <If when={inbox.status() === "online" && !inbox.visibleCards().length}>
            <Text class="px-2 text-xs text-muted-foreground">
              {inbox.query().trim() ? "No matching Missions" : "No Missions yet"}
            </Text>
          </If>
        </View>
      </Scroll>
      <If when={missionsFor(archiveKey).length > 0}>
        <Scroll class="shrink-0" style={{ maxHeight: "35%" }} onScroll={closePreview}>
          {group(
            () => archiveKey,
            () => archiveTitle,
          )}
        </Scroll>
      </If>
      <If when={inbox.status() !== "online"}>
        <Text class="px-1 text-xs text-muted-foreground">
          {inbox.status() === "loading" ? "Loading Missions…" : "Mission list offline · retrying"}
        </Text>
      </If>
    </View>
  );
}
