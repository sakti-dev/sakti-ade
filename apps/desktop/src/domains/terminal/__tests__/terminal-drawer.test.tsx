import type { ServerEvent, WorkspaceRowDto } from "@sakti-code/server";
import { fireEvent, render, screen, waitFor, within } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { setActiveProjectId } from "~/domains/project/stores/project-store";
import {
  setActiveWorkspaceId,
  setProjectWorkspaces,
} from "~/domains/workspace/stores/workspace-store";
import type { WsClient } from "~/shared/lib/ws-client";

import { TerminalDrawer } from "../components/terminal-drawer";
import {
  connectTerminalRuntime,
  disconnectTerminalRuntime,
  hydrateWorkspaceTerminals,
  isTerminalDrawerOpen,
  resetTerminalStore,
  setTerminalDrawerOpen,
  terminalsForWorkspace,
  toggleTerminalDrawer,
} from "../stores/terminal-store";

const fetchTerminalsMock = vi.hoisted(() => vi.fn());
const openTerminalMock = vi.hoisted(() => vi.fn());
const deleteTerminalMock = vi.hoisted(() => vi.fn());
const surfaceWrites = vi.hoisted(() => [] as Array<{ id: string; text: string }>);

vi.mock("~/shared/lib/server-api", async (importOriginal) => {
  const actual = await importOriginal<typeof import("~/shared/lib/server-api")>();
  return {
    ...actual,
    deleteTerminal: (...args: unknown[]) => deleteTerminalMock(...args),
    fetchWorkspaceTerminals: (...args: unknown[]) => fetchTerminalsMock(...args),
    openWorkspaceTerminal: (...args: unknown[]) => openTerminalMock(...args),
  };
});

vi.mock("../ghostty/surface", () => ({
  GhosttyTerminalSurface: {
    create: async (mount: HTMLElement) => {
      const id =
        mount.getAttribute("data-terminal-surface") ?? "unknown-surface";
      return {
        dispose: () => {},
        focus: () => {},
        setVisible: () => {},
        write: (text: string) => {
          surfaceWrites.push({ id, text });
        },
      };
    },
  },
}));

const WS_PLAN = "sakti:plan";
const WS_MISSION = "sakti:mission-1";

const makeRow = (id: string, kind: "plan" | "mission", name: string): WorkspaceRowDto => ({
  baseBranch: null,
  branch: kind === "mission" ? "sakti/mission-1" : null,
  goal: null,
  id,
  kind,
  name,
  overridesProfile: false,
  pendingApproval: null,
  phase: "done",
  projectId: "sakti",
  verifyRound: 0,
  specSummary: null,
  status: "todo",
  worktreePath: kind === "mission" ? "/tmp/sakti-wt" : "/tmp/sakti",
});

const makeWsClient = (): {
  client: WsClient;
  sent: unknown[];
  emit: (event: ServerEvent) => void;
} => {
  const listeners: Array<(event: ServerEvent) => void> = [];
  const sent: unknown[] = [];
  return {
    client: {
      onEvent: (listener: (event: ServerEvent) => void) => {
        listeners.push(listener);
        return () => {
          listeners.splice(listeners.indexOf(listener), 1);
        };
      },
      send: (cmd: unknown) => {
        sent.push(cmd);
      },
    } as unknown as WsClient,
    emit: (event: ServerEvent) => {
      for (const listener of listeners) {
        listener(event);
      }
    },
    sent,
  };
};

describe("TerminalDrawer & TerminalStore", () => {
  beforeEach(() => {
    surfaceWrites.splice(0);
    fetchTerminalsMock.mockReset();
    openTerminalMock.mockReset();
    deleteTerminalMock.mockReset();
    fetchTerminalsMock.mockResolvedValue({ terminals: [], workspaceId: WS_PLAN });
    deleteTerminalMock.mockResolvedValue(true);
    resetTerminalStore();
    setProjectWorkspaces("sakti", [
      makeRow(WS_PLAN, "plan", "Plan"),
      makeRow(WS_MISSION, "mission", "Mission 1"),
    ]);
    setActiveProjectId("sakti");
    setActiveWorkspaceId(WS_PLAN);
    flush();
  });

  afterEach(() => {
    disconnectTerminalRuntime();
    resetTerminalStore();
    flush();
  });

  it("auto-spawns a shell when opened empty and supports multi-tab create/switch/kill", async () => {
    const ws = makeWsClient();
    connectTerminalRuntime(ws.client);

    openTerminalMock
      .mockResolvedValueOnce({
        cols: 80,
        createdAt: 1,
        cwd: "/tmp/sakti",
        id: "term-1",
        kind: "shell",
        name: "zsh",
        rows: 24,
        scrollback: "initial-prompt$ ",
        status: "running",
        workspaceId: WS_PLAN,
      })
      .mockResolvedValueOnce({
        cols: 80,
        createdAt: 2,
        cwd: "/tmp/sakti",
        id: "term-2",
        kind: "shell",
        name: "zsh",
        rows: 24,
        scrollback: "",
        status: "running",
        workspaceId: WS_PLAN,
      });

    render(() => <TerminalDrawer />);
    expect(screen.queryByRole("region", { name: "Terminal drawer" })).toBeNull();

    await toggleTerminalDrawer(WS_PLAN);
    flush();

    const drawer = await screen.findByRole("region", { name: "Terminal drawer" });
    expect(openTerminalMock).toHaveBeenCalledTimes(1);
    await waitFor(() => {
      expect(surfaceWrites).toContainEqual({
        id: "term-1",
        text: "initial-prompt$ ",
      });
    });

    // Live WS output streams directly into the Ghostty surface.
    ws.emit({
      data: "echo hi\r\n",
      terminalId: "term-1",
      type: "terminal.output",
      workspaceId: WS_PLAN,
    });
    expect(surfaceWrites).toContainEqual({
      id: "term-1",
      text: "echo hi\r\n",
    });

    // Clicking 'Split terminal horizontally' adds a second pane side-by-side in the same group.
    expect(
      within(drawer).queryByRole("button", { name: "Kill active terminal" })
    ).toBeNull();
    await fireEvent.click(
      within(drawer).getByRole("button", { name: "Split terminal horizontally" })
    );
    await waitFor(() => {
      expect(openTerminalMock).toHaveBeenCalledTimes(2);
    });
    const tablist = within(drawer).getByLabelText("Terminal tabs");
    expect(within(tablist).getByText("Side by side")).toBeTruthy();
    expect(within(tablist).getAllByText("zsh")).toHaveLength(2);
    expect(drawer.querySelectorAll("[data-terminal-pane]")).toHaveLength(2);

    // Clicking the per-terminal trash button kills that terminal.
    const killButtons = within(tablist).getAllByRole("button", {
      name: "Kill zsh",
    });
    await fireEvent.click(killButtons[1]!);
    await waitFor(() => {
      expect(deleteTerminalMock).toHaveBeenCalledWith("term-2");
    });
    await waitFor(() => {
      expect(drawer.querySelectorAll("[data-terminal-pane]")).toHaveLength(1);
    });

    // Killing the last remaining terminal hides the drawer section automatically.
    await fireEvent.click(
      within(tablist).getByRole("button", { name: "Kill zsh" })
    );
    await waitFor(() => {
      expect(deleteTerminalMock).toHaveBeenCalledWith("term-1");
    });
    await waitFor(() => {
      expect(screen.queryByRole("region", { name: "Terminal drawer" })).toBeNull();
    });
  });

  it("rehydrates drawer state and scrollback when switching between workspaces", async () => {
    fetchTerminalsMock.mockImplementation(async (workspaceId: string) => {
      if (workspaceId === WS_MISSION) {
        return {
          terminals: [
            {
              cols: 80,
              createdAt: 1,
              cwd: "/tmp/sakti-wt",
              id: "mission-term-1",
              kind: "shell",
              name: "bash",
              rows: 24,
              scrollback: "mission-scrollback\r\n",
              status: "running",
              workspaceId: WS_MISSION,
            },
          ],
          workspaceId: WS_MISSION,
        };
      }
      return { terminals: [], workspaceId };
    });

    render(() => <TerminalDrawer />);

    // Open drawer in Mission workspace; Plan remains closed.
    setActiveWorkspaceId(WS_MISSION);
    flush();
    await waitFor(() => {
      expect(fetchTerminalsMock).toHaveBeenCalledWith(WS_MISSION);
    });

    await toggleTerminalDrawer(WS_MISSION);
    flush();
    expect(isTerminalDrawerOpen(WS_MISSION)).toBe(true);
    expect(isTerminalDrawerOpen(WS_PLAN)).toBe(false);
    expect(screen.getByRole("region", { name: "Terminal drawer" })).toBeTruthy();
    await waitFor(() => {
      expect(surfaceWrites).toContainEqual({
        id: "mission-term-1",
        text: "mission-scrollback\r\n",
      });
    });

    // Switching to Plan hides drawer (Plan wasn't opened), switching back re-opens it.
    setActiveWorkspaceId(WS_PLAN);
    flush();
    expect(screen.queryByRole("region", { name: "Terminal drawer" })).toBeNull();

    setActiveWorkspaceId(WS_MISSION);
    flush();
    expect(screen.getByRole("region", { name: "Terminal drawer" })).toBeTruthy();
  });

  it("auto-cleans passing one-off task terminals in background or after leaving view, while keeping failed tasks", async () => {
    const ws = makeWsClient();
    connectTerminalRuntime(ws.client);

    fetchTerminalsMock.mockResolvedValue({
      terminals: [
        {
          cols: 80,
          createdAt: 1,
          cwd: "/tmp/sakti",
          id: `script:${WS_PLAN}:check`,
          kind: "script",
          name: "check",
          rows: 24,
          scriptMode: "task",
          scrollback: "",
          status: "running",
          workspaceId: WS_PLAN,
        },
        {
          cols: 80,
          createdAt: 2,
          cwd: "/tmp/sakti",
          id: `script:${WS_PLAN}:lint`,
          kind: "script",
          name: "lint",
          rows: 24,
          scriptMode: "task",
          scrollback: "",
          status: "running",
          workspaceId: WS_PLAN,
        },
      ],
      workspaceId: WS_PLAN,
    });

    await hydrateWorkspaceTerminals(WS_PLAN);
    expect(terminalsForWorkspace(WS_PLAN)).toHaveLength(2);

    // Drawer is closed: passing `check` auto-cleans immediately.
    ws.emit({
      exitCode: 0,
      status: "exited",
      terminalId: `script:${WS_PLAN}:check`,
      type: "terminal.status",
      workspaceId: WS_PLAN,
    });
    await waitFor(() => {
      expect(deleteTerminalMock).toHaveBeenCalledWith(
        `script:${WS_PLAN}:check`
      );
    });
    expect(
      terminalsForWorkspace(WS_PLAN).some(
        (t) => t.id === `script:${WS_PLAN}:check`
      )
    ).toBe(false);

    // Failed `lint` stays in the terminal list for inspection.
    ws.emit({
      exitCode: 1,
      status: "exited",
      terminalId: `script:${WS_PLAN}:lint`,
      type: "terminal.status",
      workspaceId: WS_PLAN,
    });
    flush();
    expect(
      terminalsForWorkspace(WS_PLAN).some(
        (t) => t.id === `script:${WS_PLAN}:lint`
      )
    ).toBe(true);

    // Re-add a passing task while actively viewed: deferred until drawer closes.
    fetchTerminalsMock.mockResolvedValue({
      terminals: [
        {
          cols: 80,
          createdAt: 3,
          cwd: "/tmp/sakti",
          id: `script:${WS_PLAN}:typecheck`,
          kind: "script",
          name: "typecheck",
          rows: 24,
          scriptMode: "task",
          scrollback: "",
          status: "running",
          workspaceId: WS_PLAN,
        },
      ],
      workspaceId: WS_PLAN,
    });
    await hydrateWorkspaceTerminals(WS_PLAN);
    setTerminalDrawerOpen(WS_PLAN, true);
    ws.emit({
      exitCode: 0,
      status: "exited",
      terminalId: `script:${WS_PLAN}:typecheck`,
      type: "terminal.status",
      workspaceId: WS_PLAN,
    });
    flush();
    expect(deleteTerminalMock).not.toHaveBeenCalledWith(
      `script:${WS_PLAN}:typecheck`
    );

    setTerminalDrawerOpen(WS_PLAN, false);
    await waitFor(() => {
      expect(deleteTerminalMock).toHaveBeenCalledWith(
        `script:${WS_PLAN}:typecheck`
      );
    });
  });
});
