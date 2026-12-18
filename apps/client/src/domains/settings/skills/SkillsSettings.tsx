import { computed, resource, Scroll, signal, Text, View } from "nsh";
import { ActionButton } from "~/shared/ui/plan-controls";
import { SettingsDisclosure, SettingsSwitch, SettingsTabs } from "~/shared/ui/SettingsControls";
import { SearchField } from "~/shared/ui/SearchField";
import {
  loadSource,
  type CatalogSkill,
  type CatalogSource,
  type CatalogView,
  type InstalledSkill,
} from "./api";
import { useSkills } from "./useSkills";

const views: readonly { id: CatalogView; label: string }[] = [
  { id: "all", label: "All skills" },
  { id: "sources", label: "By source" },
];

type SkillsState = ReturnType<typeof useSkills>;
const unknownSource = "Unknown source";

export function SkillsSettings() {
  const state = useSkills();
  const localQuery = signal("");
  const enabledOnly = signal(false);
  const groups = () => {
    const query = localQuery().trim().toLowerCase();
    const groups = new Map<string | null, ReturnType<typeof state.allInstalled>>();
    for (const item of state.allInstalled()) {
      const source = item.source ?? unknownSource;
      if (
        (enabledOnly() && !item.enabled) ||
        !`${source} ${item.name}`.toLowerCase().includes(query)
      )
        continue;
      const rows = groups.get(item.source) ?? [];
      rows.push(item);
      groups.set(item.source, rows);
    }
    return [...groups.entries()].sort(([a], [b]) => {
      if (a === b) return 0;
      if (a === null) return 1;
      if (b === null) return -1;
      return a.localeCompare(b);
    });
  };
  const data = () => {
    const result = state.catalog();
    return result?.view === state.view() ? result : undefined;
  };
  const matches = () => data()?.items.length ?? 0;

  return (
    <Scroll class="flex-1">
      <View class="mx-auto w-full max-w-[1036px] gap-6 px-5 py-6">
        <Text class="text-xl font-semibold text-foreground">Skills</Text>
        <View class="gap-2">
          <Text class="text-sm font-semibold text-foreground">Installed skills</Text>
          <View class="flex-row items-center gap-2">
            <View class="min-w-0 flex-1">
              <SearchField
                label="Search installed skills"
                value={localQuery()}
                onChange={localQuery.set}
              />
            </View>
            <SettingsTabs
              label="Filter installed skills"
              options={[
                { id: "all", label: "All" },
                { id: "enabled", label: "Enabled" },
              ]}
              value={enabledOnly() ? "enabled" : "all"}
              onChange={(value) => enabledOnly.set(value === "enabled")}
            />
          </View>
          <If when={!!state.mutationError()}>
            <Text class="text-xs text-destructive">{state.mutationError()}</Text>
          </If>
          <If when={state.installed.state() === "errored"}>
            <RequestError error={state.installed.error()} retry={state.installed.refetch} />
          </If>
          <If when={state.local.state() === "errored"}>
            <RequestError error={state.local.error()} retry={state.local.refetch} />
          </If>
          <If
            when={
              (state.installed.loading() || state.local.loading()) && !state.allInstalled().length
            }
          >
            <Text class="text-xs text-muted-foreground">Loading installed skills…</Text>
          </If>
          <If
            when={
              !groups().length &&
              !state.installed.loading() &&
              !state.local.loading() &&
              state.installed.state() !== "errored" &&
              state.local.state() !== "errored"
            }
          >
            <Text class="py-2 text-xs text-muted-foreground">
              {state.allInstalled().length
                ? "No matching installed skills."
                : "No installed skills found."}
            </Text>
          </If>
          <Each of={groups()} key={([source]) => source ?? ""}>
            {(group) => <InstalledSkillGroup source={group()[0]} rows={group()[1]} state={state} />}
          </Each>
        </View>

        <View class="gap-2">
          <Text class="text-sm font-semibold text-foreground">Discover on skills.sh</Text>
          <SettingsTabs
            label="Catalog view"
            options={views}
            value={state.view()}
            onChange={state.select}
          />
          <SearchField
            label={state.view() === "sources" ? "Search sources" : "Search skills"}
            value={state.query()}
            onChange={state.query.set}
          />
          <If when={state.catalog.loading()}>
            <Text class="text-xs text-muted-foreground">Loading catalog…</Text>
          </If>
          <If when={state.catalog.state() === "errored"}>
            <RequestError error={state.catalog.error()} retry={state.catalog.refetch} />
          </If>
          <If when={!!data()?.stale}>
            <Text class="text-xs text-muted-foreground">Showing saved catalog results.</Text>
          </If>
          <If when={!matches() && state.catalog.state() === "ready"}>
            <Text class="py-2 text-xs text-muted-foreground">No matching results.</Text>
          </If>
          <View class="gap-1">
            <Each of={skillRows(data())} key={(item) => item.id}>
              {(item) => <SkillRow item={item()} state={state} />}
            </Each>
            <Each of={sourceRows(data())} key={(item) => item.source}>
              {(item) => <SourceRow item={item()} state={state} />}
            </Each>
          </View>
          <Pager
            page={state.page()}
            more={!!data()?.hasMore}
            loading={state.catalog.loading()}
            previous={state.previous}
            next={state.next}
          />
        </View>
      </View>
    </Scroll>
  );
}

function InstalledSkillGroup(props: {
  source: string | null;
  rows: InstalledSkill[];
  state: SkillsState;
}) {
  const sourceName = () => props.source ?? unknownSource;
  const status = computed(() => props.state.sourceStatus(props.source));
  return (
    <View class="overflow-hidden rounded-lg border border-workspace-outline bg-card">
      <View class="min-h-12 flex-row items-center justify-between gap-3 border-b border-workspace-outline bg-muted px-3 py-2">
        <View class="min-w-0 flex-1 gap-0.5">
          <Text class="text-sm font-semibold text-foreground">{sourceName()}</Text>
          <Text class="text-xs text-muted-foreground">
            {status().updating
              ? "Updating skills…"
              : `${status().enabled} of ${status().total} skills enabled`}
          </Text>
        </View>
        <SettingsSwitch
          label={`Toggle all skills from ${sourceName()}`}
          checked={status().checked}
          disabled={
            !!props.state.busy() ||
            props.state.installed.state() !== "ready" ||
            props.state.local.state() !== "ready"
          }
          onChange={(enabled) => props.state.toggleSource(props.source, enabled)}
        />
      </View>
      <View class="px-3 py-1">
        <Each of={props.rows} key={(item) => item.id}>
          {(item) => (
            <View class="min-h-9 flex-row items-center justify-between gap-3 pl-2">
              <Text class="min-w-0 flex-1 text-sm text-foreground">{item().name}</Text>
              <SettingsSwitch
                label={`Enable ${item().name}`}
                checked={item().enabled}
                disabled={!!props.state.busy()}
                onChange={(enabled) => props.state.toggle(item().id, enabled)}
              />
            </View>
          )}
        </Each>
      </View>
    </View>
  );
}

function skillRows(data: ReturnType<SkillsState["catalog"]>) {
  return data?.view === "all" ? data.items : [];
}
function sourceRows(data: ReturnType<SkillsState["catalog"]>) {
  return data?.view === "sources" ? data.items : [];
}

function SkillRow(props: { item: CatalogSkill; state: SkillsState }) {
  const installed = () => props.state.installedMatch(props.item);
  return (
    <View class="min-h-12 min-w-0 flex-row items-center gap-3 rounded-md border border-workspace-outline bg-card px-3 py-2">
      <View class="min-w-0 flex-1 gap-0.5">
        <Text class="text-sm font-medium text-foreground">{props.item.name}</Text>
        <Text class="text-xs text-muted-foreground">{`${props.item.source} · ${props.item.installs.toLocaleString()} installs`}</Text>
      </View>
      <ActionButton
        size="compact"
        variant="secondary"
        disabled={installed() || !!props.state.busy()}
        label={
          installed()
            ? "Installed"
            : props.state.busy() === props.item.id
              ? "Installing…"
              : "Install"
        }
        onPress={() => props.state.install(props.item)}
      />
    </View>
  );
}

function SourceRow(props: { item: CatalogSource; state: SkillsState }) {
  const expanded = signal(false);
  const page = signal(0);
  const results = resource(
    () => (expanded() ? { id: props.item.source, page: page() } : undefined),
    (next, { signal }) => loadSource(next.id, next.page, signal),
  );
  const detail = () => {
    const { skillCount, totalInstalls, stars } = props.item;
    return (
      `${skillCount.toLocaleString()} ${skillCount === 1 ? "skill" : "skills"} · ${totalInstalls.toLocaleString()} installs` +
      (stars === null ? "" : ` · ${stars.toLocaleString()} stars`)
    );
  };
  return (
    <View class="gap-1 rounded-lg border border-workspace-outline bg-card">
      <SettingsDisclosure
        label={props.item.source}
        detail={detail()}
        expanded={expanded()}
        onPress={() => expanded.set(!expanded())}
      />
      <If when={expanded()}>
        <View class="gap-1 px-3 pb-2">
          <If when={results.loading()}>
            <Text class="text-xs text-muted-foreground">Loading skills…</Text>
          </If>
          <If when={results.state() === "errored"}>
            <RequestError error={results.error()} retry={results.refetch} />
          </If>
          <Each of={results()?.items ?? []} key={(item) => item.id}>
            {(item) => <SkillRow item={item()} state={props.state} />}
          </Each>
          <Pager
            page={page()}
            more={!!results()?.hasMore}
            loading={results.loading()}
            previous={() => page.set(page() - 1)}
            next={() => page.set(page() + 1)}
          />
        </View>
      </If>
    </View>
  );
}

function RequestError(props: { error: unknown; retry: () => void }) {
  return (
    <View class="flex-row items-center justify-between gap-2 py-1">
      <Text class="min-w-0 flex-1 text-xs text-destructive">
        {props.error instanceof Error ? props.error.message : "Could not load skills."}
      </Text>
      <ActionButton label="Retry" size="compact" variant="secondary" onPress={props.retry} />
    </View>
  );
}

function Pager(props: {
  page: number;
  more: boolean;
  loading: boolean;
  previous: () => void;
  next: () => void;
}) {
  return (
    <If when={props.page > 0 || props.more}>
      <View class="flex-row items-center justify-end gap-2">
        <ActionButton
          label="Previous"
          size="compact"
          variant="secondary"
          disabled={props.loading || props.page === 0}
          onPress={props.previous}
        />
        <Text class="text-xs text-muted-foreground">{`Page ${props.page + 1}`}</Text>
        <ActionButton
          label="Next"
          size="compact"
          variant="secondary"
          disabled={props.loading || !props.more}
          onPress={props.next}
        />
      </View>
    </If>
  );
}
