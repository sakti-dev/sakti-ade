import type {
  ScriptMode,
  TerminalSessionDto,
  TerminalStatus,
} from "@sakti-code/server";
import { createSignal, createStore, flush, reconcile } from "solid-js";

import {
  deleteTerminal,
  fetchWorkspaceTerminals,
  openWorkspaceTerminal,
} from "~/shared/lib/server-api";
import type { WsClient } from "~/shared/lib/ws-client";

export interface TerminalGroup {
  id: string;
  terminalIds: string[];
}

export interface TerminalWorkspaceUiState {
  open: boolean;
  height: number;
  activeTerminalId: string | null;
  activeGroupId: string | null;
  groups: TerminalGroup[];
}

export interface TerminalTabItem {
  readonly id: string;
  readonly workspaceId: string;
  readonly kind: "shell" | "script";
  readonly scriptMode?: ScriptMode;
  readonly name: string;
  readonly command?: string;
  readonly cwd: string;
  readonly status: TerminalStatus;
  readonly exitCode?: number;
}

export const MAX_TERMINALS_PER_GROUP = 4;

const STORAGE_KEY = "sakti.terminal.v1";
const DEFAULT_HEIGHT = 240;
const MIN_HEIGHT = 140;
const MAX_HEIGHT = 520;
const MAX_SCROLLBACK_CHARS = 250_000;

export const clampTerminalHeight = (height: number): number =>
  Math.max(MIN_HEIGHT, Math.min(MAX_HEIGHT, Math.round(height)));

const normalizeGroups = (
  groups: readonly TerminalGroup[],
  validIds: readonly string[]
): TerminalGroup[] => {
  const validSet = new Set(validIds);
  const assigned = new Set<string>();
  const next: TerminalGroup[] = [];

  for (const group of groups) {
    const ids: string[] = [];
    for (const id of group.terminalIds) {
      if (validSet.has(id) && !assigned.has(id)) {
        assigned.add(id);
        ids.push(id);
      }
    }
    if (ids.length > 0) {
      next.push({ id: group.id, terminalIds: ids });
    }
  }

  for (const id of validIds) {
    if (!assigned.has(id)) {
      assigned.add(id);
      next.push({ id: `group-${id}`, terminalIds: [id] });
    }
  }
  return next;
};

const readPersistedUi = (): Record<string, TerminalWorkspaceUiState> => {
  if (typeof window === "undefined" || !window.localStorage) {
    return {};
  }
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) {
      return {};
    }
    const parsed = JSON.parse(raw) as Record<string, Partial<TerminalWorkspaceUiState>>;
    if (!parsed || typeof parsed !== "object") {
      return {};
    }
    const clean: Record<string, TerminalWorkspaceUiState> = {};
    for (const [wsId, entry] of Object.entries(parsed)) {
      if (!entry || typeof entry !== "object") {
        continue;
      }
      const rawGroups = Array.isArray(entry.groups) ? entry.groups : [];
      const groups: TerminalGroup[] = rawGroups
        .filter(
          (g): g is TerminalGroup =>
            Boolean(g) &&
            typeof g.id === "string" &&
            Array.isArray(g.terminalIds)
        )
        .map((g) => ({
          id: g.id,
          terminalIds: g.terminalIds.filter((id): id is string => typeof id === "string"),
        }));

      clean[wsId] = {
        activeGroupId:
          typeof entry.activeGroupId === "string" ? entry.activeGroupId : null,
        activeTerminalId:
          typeof entry.activeTerminalId === "string" ? entry.activeTerminalId : null,
        groups,
        height:
          typeof entry.height === "number" && Number.isFinite(entry.height)
            ? clampTerminalHeight(entry.height)
            : DEFAULT_HEIGHT,
        open: Boolean(entry.open),
      };
    }
    return clean;
  } catch {
    return {};
  }
};

const writePersistedUi = (state: Record<string, TerminalWorkspaceUiState>): void => {
  if (typeof window === "undefined" || !window.localStorage) {
    return;
  }
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(state));
  } catch {
    // Ignore storage quota errors.
  }
};

const [uiByWorkspace, setUiByWorkspace] = createStore<
  Record<string, TerminalWorkspaceUiState>
>(readPersistedUi());

const [terminalsByWorkspace, setTerminalsByWorkspace] = createSignal<
  Record<string, readonly TerminalTabItem[]>
>({});

const scrollbackByTerminal = new Map<string, string>();
const outputListeners = new Map<string, Set<(data: string) => void>>();
const pendingAutoCleanup = new Set<string>();

let activeWsClient: WsClient | null = null;
let unsubscribeWs: (() => void) | null = null;

const ensureUiEntry = (
  draft: Record<string, TerminalWorkspaceUiState>,
  workspaceId: string
): TerminalWorkspaceUiState => {
  let entry = draft[workspaceId];
  if (!entry) {
    entry = {
      activeGroupId: null,
      activeTerminalId: null,
      groups: [],
      height: DEFAULT_HEIGHT,
      open: false,
    };
    draft[workspaceId] = entry;
  }
  return entry;
};

const snapshotUiForPersist = (): Record<string, TerminalWorkspaceUiState> => {
  const out: Record<string, TerminalWorkspaceUiState> = {};
  for (const [wsId, entry] of Object.entries(uiByWorkspace)) {
    out[wsId] = {
      activeGroupId: entry.activeGroupId,
      activeTerminalId: entry.activeTerminalId,
      groups: entry.groups.map((g) => ({
        id: g.id,
        terminalIds: [...g.terminalIds],
      })),
      height: entry.height,
      open: entry.open,
    };
  }
  return out;
};

const mutateWorkspaceUi = (
  workspaceId: string,
  updater: (entry: TerminalWorkspaceUiState) => void
): void => {
  if (workspaceId.length === 0) {
    return;
  }
  flush(() => {
    setUiByWorkspace((draft) => {
      const entry = ensureUiEntry(draft, workspaceId);
      updater(entry);
    });
  });
  writePersistedUi(snapshotUiForPersist());
};

const toTabItem = (dto: TerminalSessionDto): TerminalTabItem => ({
  ...(dto.command !== undefined ? { command: dto.command } : {}),
  cwd: dto.cwd,
  ...(dto.exitCode !== undefined ? { exitCode: dto.exitCode } : {}),
  id: dto.id,
  kind: dto.kind,
  name: dto.name,
  ...(dto.scriptMode !== undefined ? { scriptMode: dto.scriptMode } : {}),
  status: dto.status,
  workspaceId: dto.workspaceId,
});

const appendScrollback = (terminalId: string, chunk: string): void => {
  const merged = (scrollbackByTerminal.get(terminalId) ?? "") + chunk;
  scrollbackByTerminal.set(
    terminalId,
    merged.length > MAX_SCROLLBACK_CHARS
      ? merged.slice(-MAX_SCROLLBACK_CHARS)
      : merged
  );
};

export const isTerminalDrawerOpen = (workspaceId: string): boolean =>
  uiByWorkspace[workspaceId]?.open ?? false;

export const terminalDrawerHeight = (workspaceId: string): number =>
  uiByWorkspace[workspaceId]?.height ?? DEFAULT_HEIGHT;

export const terminalsForWorkspace = (
  workspaceId: string
): readonly TerminalTabItem[] => terminalsByWorkspace()[workspaceId] ?? [];

export const terminalGroupsFor = (
  workspaceId: string
): readonly TerminalGroup[] => {
  const validIds = terminalsForWorkspace(workspaceId).map((t) => t.id);
  const stored = uiByWorkspace[workspaceId]?.groups ?? [];
  return normalizeGroups(stored, validIds);
};

export const activeTerminalGroupFor = (
  workspaceId: string
): TerminalGroup | null => {
  const groups = terminalGroupsFor(workspaceId);
  if (groups.length === 0) {
    return null;
  }
  const activeGroupId = uiByWorkspace[workspaceId]?.activeGroupId ?? null;
  if (activeGroupId !== null) {
    const found = groups.find((g) => g.id === activeGroupId);
    if (found) {
      return found;
    }
  }
  const activeTermId = uiByWorkspace[workspaceId]?.activeTerminalId ?? null;
  if (activeTermId !== null) {
    const byTerm = groups.find((g) => g.terminalIds.includes(activeTermId));
    if (byTerm) {
      return byTerm;
    }
  }
  return groups[0] ?? null;
};

export const activeTerminalIdFor = (workspaceId: string): string | null => {
  const list = terminalsForWorkspace(workspaceId);
  if (list.length === 0) {
    return null;
  }
  const preferred = uiByWorkspace[workspaceId]?.activeTerminalId ?? null;
  if (preferred !== null && list.some((t) => t.id === preferred)) {
    return preferred;
  }
  return activeTerminalGroupFor(workspaceId)?.terminalIds[0] ?? list[0]?.id ?? null;
};

export const scrollbackForTerminal = (terminalId: string): string =>
  scrollbackByTerminal.get(terminalId) ?? "";

export const subscribeTerminalOutput = (
  terminalId: string,
  listener: (data: string) => void
): (() => void) => {
  let set = outputListeners.get(terminalId);
  if (!set) {
    set = new Set();
    outputListeners.set(terminalId, set);
  }
  set.add(listener);
  return () => {
    set?.delete(listener);
    if (set?.size === 0) {
      outputListeners.delete(terminalId);
    }
  };
};

export const setTerminalDrawerHeight = (
  workspaceId: string,
  height: number
): void => {
  mutateWorkspaceUi(workspaceId, (entry) => {
    entry.height = clampTerminalHeight(height);
  });
};

const isTerminalActivelyViewed = (
  workspaceId: string,
  terminalId: string
): boolean =>
  isTerminalDrawerOpen(workspaceId) &&
  (activeTerminalGroupFor(workspaceId)?.terminalIds.includes(terminalId) ??
    false);

const flushDeferredAutoCleanup = (workspaceId: string): void => {
  if (pendingAutoCleanup.size === 0) {
    return;
  }
  const list = terminalsForWorkspace(workspaceId);
  for (const term of list) {
    if (
      pendingAutoCleanup.has(term.id) &&
      !isTerminalActivelyViewed(workspaceId, term.id)
    ) {
      pendingAutoCleanup.delete(term.id);
      void closeTerminal(workspaceId, term.id);
    }
  }
};

export const setTerminalDrawerOpen = (
  workspaceId: string,
  open: boolean
): void => {
  mutateWorkspaceUi(workspaceId, (entry) => {
    entry.open = open;
  });
  if (!open) {
    flushDeferredAutoCleanup(workspaceId);
  }
};

export const selectTerminal = (
  workspaceId: string,
  terminalId: string
): void => {
  const groups = terminalGroupsFor(workspaceId);
  const group = groups.find((g) => g.terminalIds.includes(terminalId));
  mutateWorkspaceUi(workspaceId, (entry) => {
    entry.activeTerminalId = terminalId;
    if (group) {
      entry.activeGroupId = group.id;
    }
  });
  flushDeferredAutoCleanup(workspaceId);
};

export const selectTerminalGroup = (
  workspaceId: string,
  groupId: string
): void => {
  const groups = terminalGroupsFor(workspaceId);
  const group = groups.find((g) => g.id === groupId);
  if (!group) {
    return;
  }
  mutateWorkspaceUi(workspaceId, (entry) => {
    entry.activeGroupId = group.id;
    if (
      entry.activeTerminalId === null ||
      !group.terminalIds.includes(entry.activeTerminalId)
    ) {
      entry.activeTerminalId = group.terminalIds[0] ?? null;
    }
  });
  flushDeferredAutoCleanup(workspaceId);
};

export const openTerminalDrawerTo = (
  workspaceId: string,
  terminalId?: string
): void => {
  const groups = terminalGroupsFor(workspaceId);
  const group =
    terminalId !== undefined
      ? groups.find((g) => g.terminalIds.includes(terminalId))
      : undefined;
  mutateWorkspaceUi(workspaceId, (entry) => {
    entry.open = true;
    if (terminalId !== undefined) {
      entry.activeTerminalId = terminalId;
      if (group) {
        entry.activeGroupId = group.id;
      }
    }
  });
};

export const scriptTerminalId = (
  workspaceId: string,
  scriptName: string
): string => `script:${workspaceId}:${scriptName}`;

export const openScriptTerminal = async (
  workspaceId: string,
  scriptName: string,
  ensureStarted?: () => Promise<void>
): Promise<void> => {
  const terminalId = scriptTerminalId(workspaceId, scriptName);
  const exists = terminalsForWorkspace(workspaceId).some(
    (t) => t.id === terminalId
  );
  if (!exists) {
    await hydrateWorkspaceTerminals(workspaceId);
  }
  const stillMissing = !terminalsForWorkspace(workspaceId).some(
    (t) => t.id === terminalId
  );
  if (stillMissing && ensureStarted) {
    await ensureStarted();
    await hydrateWorkspaceTerminals(workspaceId);
  }
  openTerminalDrawerTo(workspaceId, terminalId);
};

export const sendTerminalInput = (terminalId: string, data: string): void => {
  activeWsClient?.send({
    data,
    terminalId,
    type: "terminal.input",
  });
};

export const sendTerminalResize = (
  terminalId: string,
  cols: number,
  rows: number
): void => {
  activeWsClient?.send({
    cols,
    rows,
    terminalId,
    type: "terminal.resize",
  });
};

export const hydrateWorkspaceTerminals = async (
  workspaceId: string
): Promise<void> => {
  if (workspaceId.length === 0) {
    return;
  }
  const dto = await fetchWorkspaceTerminals(workspaceId);
  if (!dto) {
    return;
  }
  flush(() => {
    for (const term of dto.terminals) {
      scrollbackByTerminal.set(term.id, term.scrollback);
    }
    setTerminalsByWorkspace((prev) => ({
      ...prev,
      [workspaceId]: dto.terminals.map(toTabItem),
    }));
  });
  const validIds = dto.terminals.map((t) => t.id);
  mutateWorkspaceUi(workspaceId, (entry) => {
    entry.groups = normalizeGroups(entry.groups, validIds);
    if (
      entry.activeTerminalId !== null &&
      !validIds.includes(entry.activeTerminalId)
    ) {
      entry.activeTerminalId = validIds[0] ?? null;
    }
    if (
      entry.activeGroupId !== null &&
      !entry.groups.some((g) => g.id === entry.activeGroupId)
    ) {
      entry.activeGroupId = entry.groups[0]?.id ?? null;
    }
  });
};

export const createShellTerminal = async (
  workspaceId: string,
  options?: { readonly name?: string; readonly cols?: number; readonly rows?: number }
): Promise<TerminalTabItem | null> => {
  if (workspaceId.length === 0) {
    return null;
  }
  const created = await openWorkspaceTerminal(workspaceId, options);
  if (!created) {
    return null;
  }
  const tab = toTabItem(created);
  scrollbackByTerminal.set(created.id, created.scrollback);
  flush(() => {
    setTerminalsByWorkspace((prev) => {
      const existing = prev[workspaceId] ?? [];
      if (existing.some((t) => t.id === tab.id)) {
        return {
          ...prev,
          [workspaceId]: existing.map((t) => (t.id === tab.id ? tab : t)),
        };
      }
      return { ...prev, [workspaceId]: [...existing, tab] };
    });
  });
  const groupId = `group-${tab.id}`;
  mutateWorkspaceUi(workspaceId, (entry) => {
    const validIds = terminalsForWorkspace(workspaceId).map((t) => t.id);
    const normalized = normalizeGroups(entry.groups, validIds);
    if (!normalized.some((g) => g.terminalIds.includes(tab.id))) {
      normalized.push({ id: groupId, terminalIds: [tab.id] });
    }
    entry.groups = normalized;
    entry.open = true;
    entry.activeTerminalId = tab.id;
    entry.activeGroupId =
      normalized.find((g) => g.terminalIds.includes(tab.id))?.id ?? groupId;
  });
  return tab;
};

export const splitActiveTerminal = async (
  workspaceId: string
): Promise<TerminalTabItem | null> => {
  if (workspaceId.length === 0) {
    return null;
  }
  const currentGroup = activeTerminalGroupFor(workspaceId);
  if (!currentGroup || currentGroup.terminalIds.length >= MAX_TERMINALS_PER_GROUP) {
    return null;
  }
  const created = await openWorkspaceTerminal(workspaceId);
  if (!created) {
    return null;
  }
  const tab = toTabItem(created);
  scrollbackByTerminal.set(created.id, created.scrollback);
  flush(() => {
    setTerminalsByWorkspace((prev) => {
      const existing = prev[workspaceId] ?? [];
      return { ...prev, [workspaceId]: [...existing, tab] };
    });
  });
  mutateWorkspaceUi(workspaceId, (entry) => {
    const existingIds = terminalsForWorkspace(workspaceId).map((t) => t.id);
    const baseGroups = normalizeGroups(
      entry.groups,
      existingIds.filter((id) => id !== tab.id)
    );
    const target = baseGroups.find((g) => g.id === currentGroup.id);
    if (target) {
      target.terminalIds.push(tab.id);
    } else {
      baseGroups.push({ id: currentGroup.id, terminalIds: [tab.id] });
    }
    entry.groups = baseGroups;
    entry.open = true;
    entry.activeGroupId = currentGroup.id;
    entry.activeTerminalId = tab.id;
  });
  return tab;
};

export const toggleTerminalDrawer = async (
  workspaceId: string
): Promise<void> => {
  if (workspaceId.length === 0) {
    return;
  }
  const currentlyOpen = isTerminalDrawerOpen(workspaceId);
  if (currentlyOpen) {
    setTerminalDrawerOpen(workspaceId, false);
    return;
  }
  setTerminalDrawerOpen(workspaceId, true);
  if (terminalsForWorkspace(workspaceId).length === 0) {
    await hydrateWorkspaceTerminals(workspaceId);
    if (
      isTerminalDrawerOpen(workspaceId) &&
      terminalsForWorkspace(workspaceId).length === 0
    ) {
      const created = await createShellTerminal(workspaceId);
      if (!created) {
        setTerminalDrawerOpen(workspaceId, false);
      }
    }
  }
};

export const closeTerminal = async (
  workspaceId: string,
  terminalId: string
): Promise<void> => {
  const existing = terminalsForWorkspace(workspaceId);
  const remaining = existing.filter((t) => t.id !== terminalId);
  scrollbackByTerminal.delete(terminalId);
  flush(() => {
    setTerminalsByWorkspace((prev) => ({
      ...prev,
      [workspaceId]: remaining,
    }));
  });
  mutateWorkspaceUi(workspaceId, (entry) => {
    const remainingIds = remaining.map((t) => t.id);
    entry.groups = normalizeGroups(entry.groups, remainingIds);
    if (remainingIds.length === 0) {
      entry.open = false;
      entry.activeTerminalId = null;
      entry.activeGroupId = null;
      return;
    }
    if (entry.activeTerminalId === terminalId) {
      const currentGroup = entry.groups.find((g) => g.id === entry.activeGroupId);
      entry.activeTerminalId =
        currentGroup?.terminalIds[0] ?? remainingIds[0] ?? null;
    }
    if (
      entry.activeGroupId !== null &&
      !entry.groups.some((g) => g.id === entry.activeGroupId)
    ) {
      entry.activeGroupId = entry.groups[0]?.id ?? null;
    }
  });
  await deleteTerminal(terminalId);
};

export const connectTerminalRuntime = (client: WsClient): void => {
  unsubscribeWs?.();
  activeWsClient = client;
  unsubscribeWs = client.onEvent((event) => {
    if (event.type === "terminal.output") {
      appendScrollback(event.terminalId, event.data);
      const listeners = outputListeners.get(event.terminalId);
      if (listeners) {
        for (const listener of listeners) {
          listener(event.data);
        }
      }
      return;
    }
    if (event.type === "terminal.status") {
      if (event.deleted) {
        pendingAutoCleanup.delete(event.terminalId);
        scrollbackByTerminal.delete(event.terminalId);
        setTerminalsByWorkspace((prev) => {
          const list = prev[event.workspaceId];
          if (!list) {
            return prev;
          }
          return {
            ...prev,
            [event.workspaceId]: list.filter((t) => t.id !== event.terminalId),
          };
        });
        return;
      }
      const existingList = terminalsForWorkspace(event.workspaceId);
      const matched = existingList.find((t) => t.id === event.terminalId);
      if (!matched) {
        void hydrateWorkspaceTerminals(event.workspaceId);
        return;
      }
      setTerminalsByWorkspace((prev) => {
        const list = prev[event.workspaceId] ?? [];
        return {
          ...prev,
          [event.workspaceId]: list.map((t) =>
            t.id === event.terminalId
              ? {
                  ...t,
                  ...(event.exitCode !== undefined
                    ? { exitCode: event.exitCode }
                    : {}),
                  status: event.status,
                }
              : t
          ),
        };
      });
      if (
        event.status === "exited" &&
        matched.kind === "script" &&
        matched.scriptMode === "task" &&
        event.exitCode === 0
      ) {
        if (isTerminalActivelyViewed(event.workspaceId, event.terminalId)) {
          pendingAutoCleanup.add(event.terminalId);
        } else {
          void closeTerminal(event.workspaceId, event.terminalId);
        }
      }
    }
  });
};

export const disconnectTerminalRuntime = (): void => {
  unsubscribeWs?.();
  unsubscribeWs = null;
  activeWsClient = null;
};

export const resetTerminalStore = (): void => {
  disconnectTerminalRuntime();
  scrollbackByTerminal.clear();
  outputListeners.clear();
  pendingAutoCleanup.clear();
  flush(() => {
    setTerminalsByWorkspace({});
    setUiByWorkspace(reconcile({}));
  });
  if (typeof window !== "undefined" && window.localStorage) {
    window.localStorage.removeItem(STORAGE_KEY);
  }
};
