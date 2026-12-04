import { flush } from "solid-js";
import { beforeEach, describe, expect, it } from "vitest";

import { setActiveProjectId } from "~/domains/project/stores/project-store";
import {
  missions,
  setActiveWorkspaceId,
} from "~/domains/workspace/stores/workspace-store";

import {
  activateTab,
  activeTabId,
  CHAT_TAB_ID,
  closeTab,
  openTab,
  resetTabs,
  tabs,
} from "../stores/tabs-store";

describe("tabs store", () => {
  beforeEach(() => {
    resetTabs();
    setActiveProjectId("sakti-code");
    setActiveWorkspaceId("plan");
    // Solid 2 commits signal writes on a microtask; flush so reads see them.
    flush();
  });

  it("starts every workspace with Chat as the pinned first tab", () => {
    expect(tabs()).toStrictEqual([
      { id: CHAT_TAB_ID, title: "Chat", pinned: true },
    ]);
    expect(activeTabId()).toBe(CHAT_TAB_ID);
  });

  it("refuses to close the pinned Chat tab", () => {
    closeTab(CHAT_TAB_ID);

    expect(tabs()).toHaveLength(1);
    expect(activeTabId()).toBe(CHAT_TAB_ID);
  });

  it("opens a tab and activates it", () => {
    openTab("session.ts");

    expect(tabs().map((tab) => tab.title)).toStrictEqual([
      "Chat",
      "session.ts",
    ]);
    expect(activeTabId()).toBe(tabs()[1].id);
  });

  it("activates an existing tab by id", () => {
    openTab("session.ts");
    openTab("app.tsx");
    const chatThenSession = tabs();
    activateTab(chatThenSession[0].id);
    expect(activeTabId()).toBe(CHAT_TAB_ID);

    activateTab(chatThenSession[1].id);
    expect(activeTabId()).toBe(chatThenSession[1].id);
  });

  it("ignores activating an unknown tab id", () => {
    openTab("session.ts");
    activateTab("tab-does-not-exist");

    expect(activeTabId()).toBe(tabs()[1].id);
  });

  it("closes a background tab without changing the active tab", () => {
    openTab("session.ts");
    openTab("app.tsx");
    const [, session, app] = tabs();

    closeTab(session.id);

    expect(tabs().map((tab) => tab.id)).toStrictEqual([CHAT_TAB_ID, app.id]);
    expect(activeTabId()).toBe(app.id);
  });

  it("activates the previous tab when closing the active tab", () => {
    openTab("session.ts");
    openTab("app.tsx");
    const [, session, app] = tabs();

    closeTab(app.id);

    expect(tabs().map((tab) => tab.title)).toStrictEqual([
      "Chat",
      "session.ts",
    ]);
    expect(activeTabId()).toBe(session.id);
  });

  it("falls back to Chat when closing the last closable tab", () => {
    openTab("session.ts");
    const [_, session] = tabs();

    closeTab(session.id);

    expect(tabs()).toHaveLength(1);
    expect(activeTabId()).toBe(CHAT_TAB_ID);
  });

  it("scopes tabs per workspace: other workspaces start with only Chat", () => {
    openTab("plan-notes.md");
    const [mission] = missions();

    setActiveWorkspaceId(mission.id);
    flush();

    expect(tabs().map((tab) => tab.title)).toStrictEqual(["Chat"]);
    expect(activeTabId()).toBe(CHAT_TAB_ID);

    openTab("mission-brief.md");
    expect(tabs().map((tab) => tab.title)).toStrictEqual([
      "Chat",
      "mission-brief.md",
    ]);
  });

  it("restores each workspace's tabs and active tab when switching back", () => {
    openTab("plan-notes.md");
    const [, planSessionTab] = tabs();
    const [mission] = missions();

    setActiveWorkspaceId(mission.id);
    flush();
    openTab("mission-brief.md");
    const [, missionTab] = tabs();

    setActiveWorkspaceId("plan");
    flush();
    expect(tabs().map((tab) => tab.id)).toStrictEqual([
      CHAT_TAB_ID,
      planSessionTab.id,
    ]);
    expect(activeTabId()).toBe(planSessionTab.id);

    setActiveWorkspaceId(mission.id);
    flush();
    expect(tabs().map((tab) => tab.id)).toStrictEqual([
      CHAT_TAB_ID,
      missionTab.id,
    ]);
    expect(activeTabId()).toBe(missionTab.id);
  });

  it("scopes tabs per project, preserving each project's workspaces", () => {
    openTab("sakti-file.ts");

    setActiveProjectId("api-gateway");
    flush();

    expect(tabs().map((tab) => tab.title)).toStrictEqual(["Chat"]);

    setActiveProjectId("sakti-code");
    flush();
    expect(tabs().map((tab) => tab.title)).toStrictEqual([
      "Chat",
      "sakti-file.ts",
    ]);
  });
});
