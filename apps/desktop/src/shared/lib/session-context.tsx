import { createContext, createEffect, useContext } from "solid-js";
import type { ParentProps } from "solid-js";

import {
  activeProjectId,
  projects,
  setActiveProjectId,
} from "~/domains/project/stores/project-store";
import {
  activeProfileId,
  setActiveProfileId,
} from "~/domains/settings/stores/profiles-store";
import {
  MEMORY_MODES,
  memoryMode,
  setMemoryMode,
} from "~/domains/settings/stores/settings-store";
import type { MemoryMode } from "~/domains/settings/stores/settings-store";
import {
  hydrateTabsState,
  nextTabNumber,
  tabsByScope,
} from "~/domains/tabs/stores/tabs-store";
import type { WorkspaceTabsState } from "~/domains/tabs/stores/tabs-store";
import {
  activeWorkspaceByProject,
  hydrateActiveWorkspaces,
} from "~/domains/workspace/stores/workspace-store";

export const SESSION_STORAGE_KEY = "sakti-code:v1:session";

export interface SessionSnapshot {
  version: 1;
  activeProjectId: string;
  activeWorkspaceByProject: Record<string, string>;
  tabsByScope: Record<string, WorkspaceTabsState>;
  nextTabNumber: number;
  memoryMode: MemoryMode;
  activeProfileId: string;
}

export interface SessionContextValue {
  clearSession: () => void;
}

const SessionContext = createContext<SessionContextValue>();

const readStoredSession = (): Partial<SessionSnapshot> | null => {
  try {
    const raw = window.localStorage.getItem(SESSION_STORAGE_KEY);
    if (!raw) {
      return null;
    }
    const parsed = JSON.parse(raw) as Partial<SessionSnapshot>;
    if (parsed?.version !== 1) {
      return null;
    }
    return parsed;
  } catch {
    return null;
  }
};

const writeStoredSession = (snapshot: SessionSnapshot): void => {
  try {
    window.localStorage.setItem(SESSION_STORAGE_KEY, JSON.stringify(snapshot));
  } catch {
    // Ignore storage quota or restricted environment errors.
  }
};

const applyStoredSession = (stored: Partial<SessionSnapshot>): void => {
  // Projects may not be synced yet on boot (empty list): apply the stored id
  // verbatim then. Once projects are known, unknown ids are rejected and the
  // store falls back to the first project.
  if (
    stored.activeProjectId !== undefined &&
    (projects().length === 0 ||
      projects().some((project) => project.id === stored.activeProjectId))
  ) {
    setActiveProjectId(stored.activeProjectId);
  }

  if (stored.activeWorkspaceByProject) {
    hydrateActiveWorkspaces(stored.activeWorkspaceByProject);
  }

  if (stored.tabsByScope) {
    hydrateTabsState(stored.tabsByScope, stored.nextTabNumber);
  }

  if (
    stored.memoryMode &&
    MEMORY_MODES.includes(stored.memoryMode as MemoryMode)
  ) {
    // `setMemoryMode` coerces the v1-locked modes back to `"standard"`, so a
    // session persisted while Observational Memory was still togglable heals
    // itself instead of restoring a surface that no longer exists.
    setMemoryMode(stored.memoryMode);
  }

  if (stored.activeProfileId) {
    setActiveProfileId(stored.activeProfileId);
  }
};

export interface SessionProviderProps extends ParentProps {
  persist?: boolean;
}

const clearSession = (): void => {
  try {
    window.localStorage.removeItem(SESSION_STORAGE_KEY);
  } catch {
    // Ignore storage errors.
  }
};

/**
 * Root context provider that hydrates and persists cross-domain session state
 * (active project, active workspace per project, open tabs, and settings) to localStorage.
 */
export const SessionProvider = (props: SessionProviderProps) => {
  let hydrated = false;

  if (props.persist === false) {
    hydrated = true;
  } else {
    queueMicrotask(() => {
      const stored = readStoredSession();
      if (stored) {
        applyStoredSession(stored);
      }
      hydrated = true;
    });
  }

  createEffect(
    (): SessionSnapshot => ({
      version: 1,
      activeProjectId: activeProjectId(),
      activeWorkspaceByProject: activeWorkspaceByProject(),
      tabsByScope: tabsByScope(),
      nextTabNumber: nextTabNumber(),
      memoryMode: memoryMode(),
      activeProfileId: activeProfileId(),
    }),
    (snapshot) => {
      if (hydrated && props.persist !== false) {
        writeStoredSession(snapshot);
      }
    }
  );

  return (
    <SessionContext value={{ clearSession }}>{props.children}</SessionContext>
  );
};

export const useSession = (): SessionContextValue => {
  const ctx = useContext(SessionContext);
  if (!ctx) {
    throw new Error("useSession must be used within a SessionProvider");
  }
  return ctx;
};
