import { render } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { beforeEach, describe, expect, it } from "vitest";

import {
  activeProjectId,
  setActiveProjectId,
  setProjects,
} from "~/domains/project/stores/project-store";
import {
  activeProfileId,
  setActiveProfileId,
} from "~/domains/settings/stores/profiles-store";
import {
  memoryMode,
  setMemoryMode,
} from "~/domains/settings/stores/settings-store";
import {
  activeTabId,
  openFileTab,
  resetTabs,
  tabs,
} from "~/domains/tabs/stores/tabs-store";
import {
  activeWorkspaceId,
  addMission,
  planWorkspaceId,
  resetWorkspaces,
  setActiveWorkspaceId,
} from "~/domains/workspace/stores/workspace-store";
import {
  SESSION_STORAGE_KEY,
  SessionProvider,
} from "~/shared/lib/session-context";

describe(SessionProvider, () => {
  beforeEach(() => {
    window.localStorage.clear();
    // Server-synced projects: hydrate-time validation checks against these.
    setProjects([
      {
        defaultBranch: null,
        initials: "SC",
        id: "sakti-code",
        name: "sakti-code",
        path: "~/CODE/sakti-code-new",
      },
    ]);
    setActiveProjectId("sakti-code");
    resetWorkspaces();
    resetTabs();
    setMemoryMode("standard");
    setActiveProfileId("balanced");
  });

  it("persists project, workspace, tabs, and settings to localStorage", async () => {
    render(() => (
      <SessionProvider>
        <div>App</div>
      </SessionProvider>
    ));

    await Promise.resolve();

    const missionId = "test-mission";
    addMission({
      approval: null,
      branch: "feat/test",
      goal: "Test persistence",
      id: missionId,
      name: "Test Mission",
      phase: "specify",
      verifyRound: 0,
      specSummary: null,
      status: "todo",
    });
    setActiveWorkspaceId(missionId);
    openFileTab("src/index.ts");
    setMemoryMode("observational");
    setActiveProfileId("deep");
    flush();

    const raw = window.localStorage.getItem(SESSION_STORAGE_KEY);
    expect(raw).toBeTruthy();

    const parsed = JSON.parse(raw as string);
    expect(parsed).toMatchObject({
      version: 1,
      activeProjectId: "sakti-code",
      activeWorkspaceByProject: { "sakti-code": missionId },
      // Observational Memory is disabled in v1: the store coerces it back.
      memoryMode: "standard",
      activeProfileId: "deep",
    });
    expect(parsed.tabsByScope[missionId].tabs).toHaveLength(2);
  });

  it("hydrates saved session state on mount", async () => {
    const missionId = "hydrate-mission";
    addMission({
      approval: null,
      branch: "feat/hydrate",
      goal: "Test hydration",
      id: missionId,
      name: "Hydrate Mission",
      phase: "specify",
      verifyRound: 0,
      specSummary: null,
      status: "todo",
    });

    window.localStorage.setItem(
      SESSION_STORAGE_KEY,
      JSON.stringify({
        version: 1,
        activeProjectId: "sakti-code",
        activeWorkspaceByProject: { "sakti-code": missionId },
        tabsByScope: {
          [missionId]: {
            tabs: [
              { id: "chat", title: "Chat", pinned: true },
              { id: "file:README.md", title: "README.md", pinned: false },
            ],
            activeTabId: "file:README.md",
          },
        },
        nextTabNumber: 3,
        memoryMode: "observational",
        activeProfileId: "fast",
      })
    );

    render(() => (
      <SessionProvider>
        <div>App</div>
      </SessionProvider>
    ));

    await Promise.resolve();
    expect(activeProjectId()).toBe("sakti-code");
    expect(activeWorkspaceId()).toBe(missionId);
    expect(activeTabId()).toBe("file:README.md");
    expect(tabs()).toHaveLength(2);
    expect({
      memoryMode: memoryMode(),
      activeProfileId: activeProfileId(),
    }).toStrictEqual({
      memoryMode: "standard",
      activeProfileId: "fast",
    });
  });

  it("falls back gracefully on corrupt JSON or unknown IDs", async () => {
    window.localStorage.setItem(SESSION_STORAGE_KEY, "{not-valid-json");

    render(() => (
      <SessionProvider>
        <div>App</div>
      </SessionProvider>
    ));

    await Promise.resolve();
    expect(activeProjectId()).toBe("sakti-code");
    expect(activeWorkspaceId()).toBe(planWorkspaceId());

    window.localStorage.setItem(
      SESSION_STORAGE_KEY,
      JSON.stringify({
        version: 1,
        activeProjectId: "non-existent",
        activeWorkspaceByProject: { "sakti-code": "non-existent-mission" },
      })
    );

    render(() => (
      <SessionProvider>
        <div>App</div>
      </SessionProvider>
    ));

    await Promise.resolve();
    // Unknown stored ids fall back to the project's Plan workspace.
    expect(activeProjectId()).toBe("sakti-code");
    expect(activeWorkspaceId()).toBe(planWorkspaceId());
  });
});
