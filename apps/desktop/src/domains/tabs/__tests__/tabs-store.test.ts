import type { WorkspaceRowDto } from "@sakti-code/server";
import { flush } from "solid-js";
import { beforeEach, describe, expect, it } from "vitest";

import { setActiveProjectId } from "~/domains/project/stores/project-store";
import {
  setActiveWorkspaceId,
  setProjectWorkspaces,
} from "~/domains/workspace/stores/workspace-store";

import {
  activateTab,
  activeTabId,
  CHAT_TAB_ID,
  closeTab,
  openScriptTab,
  openTab,
  resetTabs,
  scriptTabScriptName,
  tabs,
} from "../stores/tabs-store";

const PROJECT = "sakti-code";
const PLAN = `${PROJECT}:plan`;
const MISSION = `${PROJECT}:mission-1`;

const workspaceRows: WorkspaceRowDto[] = [
  {
    branch: null,
    id: PLAN,
    kind: "plan",
    baseBranch: null,
    goal: null,
    overridesProfile: false,
    pendingApproval: null,
    phase: "done",
    reviewRound: 0,
    specSummary: null,
    name: "Plan",
    projectId: PROJECT,
    status: "todo",
    worktreePath: "/tmp/sakti",
  },
  {
    branch: "wt/session",
    id: MISSION,
    kind: "mission",
    baseBranch: "main",
    goal: null,
    overridesProfile: false,
    pendingApproval: null,
    phase: "specify",
    reviewRound: 0,
    specSummary: null,
    name: "Session mission",
    projectId: PROJECT,
    status: "in_progress",
    worktreePath: "/tmp/wt",
  },
];

describe("tabs store", () => {
  beforeEach(() => {
    resetTabs();
    setProjectWorkspaces(PROJECT, workspaceRows);
    setActiveProjectId(PROJECT);
    setActiveWorkspaceId(PLAN);
    // Solid 2 commits signal writes on a microtask; flush so reads see them.
    flush();
  });

  it("starts every workspace with Chat as the pinned first tab", () => {
    expect(tabs()).toStrictEqual([
      { id: CHAT_TAB_ID, pinned: true, title: "Chat" },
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
    expect(activeTabId()).toBe(tabs()[1]?.id);
  });

  it("activates an existing tab by id", () => {
    openTab("session.ts");
    openTab("app.tsx");
    const [chat, session] = tabs();

    activateTab(chat?.id ?? "");
    expect(activeTabId()).toBe(CHAT_TAB_ID);

    activateTab(session?.id ?? "");
    expect(activeTabId()).toBe(session?.id);
  });

  it("ignores activating an unknown tab id", () => {
    openTab("session.ts");
    activateTab("tab-does-not-exist");

    expect(activeTabId()).toBe(tabs()[1]?.id);
  });

  it("closes a background tab without changing the active tab", () => {
    openTab("session.ts");
    openTab("app.tsx");
    const [, session, appTab] = tabs();

    closeTab(session?.id ?? "");

    expect(tabs().map((tab) => tab.id)).toStrictEqual([
      CHAT_TAB_ID,
      appTab?.id,
    ]);
    expect(activeTabId()).toBe(appTab?.id);
  });

  it("activates the previous tab when closing the active tab", () => {
    openTab("session.ts");
    openTab("app.tsx");
    const [, session, appTab] = tabs();

    closeTab(appTab?.id ?? "");

    expect(tabs().map((tab) => tab.title)).toStrictEqual([
      "Chat",
      "session.ts",
    ]);
    expect(activeTabId()).toBe(session?.id);
  });

  it("falls back to Chat when closing the last closable tab", () => {
    openTab("session.ts");
    const [, session] = tabs();

    closeTab(session?.id ?? "");

    expect(tabs()).toHaveLength(1);
    expect(activeTabId()).toBe(CHAT_TAB_ID);
  });

  it("opens one runner tab per named script and reuses the existing one", () => {
    openScriptTab("server");

    expect(tabs().map((tab) => tab.title)).toStrictEqual(["Chat", "server"]);
    expect(activeTabId()).toBe("script:server");
    expect(scriptTabScriptName("script:server")).toBe("server");
    expect(scriptTabScriptName(CHAT_TAB_ID)).toBeNull();

    activateTab(CHAT_TAB_ID);
    openScriptTab("server");
    expect(tabs()).toHaveLength(2);
    expect(activeTabId()).toBe("script:server");

    openScriptTab("check");
    expect(tabs().map((tab) => tab.title)).toStrictEqual([
      "Chat",
      "server",
      "check",
    ]);
    expect(scriptTabScriptName("script:check")).toBe("check");
  });

  it("scopes script tabs per workspace", () => {
    openScriptTab("server");

    setActiveWorkspaceId(MISSION);
    flush();
    expect(tabs().map((tab) => tab.title)).toStrictEqual(["Chat"]);
    openScriptTab("check");
    expect(tabs().map((tab) => tab.title)).toStrictEqual(["Chat", "check"]);

    setActiveWorkspaceId(PLAN);
    flush();
    expect(tabs().map((tab) => tab.title)).toStrictEqual(["Chat", "server"]);
    expect(activeTabId()).toBe("script:server");
  });

  it("scopes tabs per project, preserving each project's workspaces", () => {
    openTab("sakti-file.ts");

    setActiveProjectId("api-gateway");
    flush();
    expect(tabs().map((tab) => tab.title)).toStrictEqual(["Chat"]);

    setActiveProjectId(PROJECT);
    flush();
    expect(tabs().map((tab) => tab.title)).toStrictEqual([
      "Chat",
      "sakti-file.ts",
    ]);
  });
});
