import type { WorkspaceRowDto } from "@sakti-code/server";
import {
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { setActiveProjectId } from "~/domains/project/stores/project-store";
import { resetScripts } from "~/domains/tabs/stores/scripts-store";
import { resetTabs } from "~/domains/tabs/stores/tabs-store";
import {
  activeTerminalIdFor,
  isTerminalDrawerOpen,
  resetTerminalStore,
} from "~/domains/terminal/stores/terminal-store";
import {
  setActiveWorkspaceId,
  setProjectWorkspaces,
} from "~/domains/workspace/stores/workspace-store";

import { Inspector } from "../components/inspector";
import {
  resetContextState,
  resetFilesState,
  setActivePane,
} from "../stores/inspector-store";
import {
  CONTEXT_WORKSPACE_ID,
  fixtureContext,
} from "./workspace-context-fixture";

const controlScriptMock = vi.hoisted(() => vi.fn());
const fetchScriptsMock = vi.hoisted(() => vi.fn());
const fetchTreeMock = vi.hoisted(() => vi.fn());
const fetchContextMock = vi.hoisted(() => vi.fn());

vi.mock("~/shared/lib/server-api", async (importOriginal) => {
  const actual =
    await importOriginal<typeof import("~/shared/lib/server-api")>();
  return {
    ...actual,
    controlScript: (...args: unknown[]) => controlScriptMock(...args),
    fetchWorkspaceContext: (...args: unknown[]) => fetchContextMock(...args),
    fetchWorkspaceFileSearch: async () => null,
    fetchWorkspaceFileTree: (...args: unknown[]) => fetchTreeMock(...args),
    fetchWorkspaceScripts: (...args: unknown[]) => fetchScriptsMock(...args),
    fetchWorkspaceTerminals: async () => ({
      terminals: [
        {
          cols: 80,
          createdAt: 1,
          cwd: "/tmp/sakti",
          id: `script:${WS}:server`,
          kind: "script",
          name: "server",
          rows: 24,
          scrollback: "",
          status: "running",
          workspaceId: WS,
        },
      ],
      workspaceId: WS,
    }),
  };
});

const WS = CONTEXT_WORKSPACE_ID;

const planRow: WorkspaceRowDto = {
  baseBranch: null,
  branch: null,
  goal: null,
  id: WS,
  kind: "plan",
  name: "Plan",
  overridesProfile: false,
  pendingApproval: null,
  phase: "done",
  projectId: "sakti-code",
  verifyRound: 0,
  specSummary: null,
  status: "todo",
  worktreePath: "/tmp/sakti",
};

describe("ScriptsAccordion in Inspector", () => {
  beforeEach(() => {
    controlScriptMock.mockReset();
    fetchScriptsMock.mockReset();
    fetchTreeMock.mockReset();
    fetchContextMock.mockReset();
    fetchTreeMock.mockResolvedValue({
      files: [{ path: "PRODUCT.md", status: null }],
      folders: [],
      isGit: true,
      root: "/tmp/sakti",
      workspaceId: WS,
    });
    fetchContextMock.mockResolvedValue(fixtureContext());
    fetchScriptsMock.mockResolvedValue({
      scripts: [],
      states: [],
      workspaceId: WS,
    });
    resetFilesState();
    resetContextState();
    resetScripts();
    resetTerminalStore();
    resetTabs();
    setProjectWorkspaces("sakti-code", [planRow]);
    setActiveProjectId("sakti-code");
    setActiveWorkspaceId(WS);
    flush();
  });

  afterEach(() => {
    setActivePane("files");
    resetFilesState();
    resetContextState();
    resetScripts();
    resetTerminalStore();
    resetTabs();
    flush();
  });

  it("hides the Scripts accordion when no scripts are declared", async () => {
    render(() => <Inspector />);

    await waitFor(() => {
      expect(fetchScriptsMock).toHaveBeenCalledWith(WS);
    });
    flush();

    expect(screen.queryByRole("region", { name: "Scripts" })).toBeNull();
  });

  it("renders expanded by default in both Files and Context tabs with live background status", async () => {
    fetchScriptsMock.mockResolvedValue({
      scripts: [
        { command: "pnpm dev", name: "server" },
        { command: "pnpm check", name: "check" },
      ],
      states: [
        { script: "server", state: "running" },
        { exitCode: 1, script: "check", state: "exited" },
      ],
      workspaceId: WS,
    });
    controlScriptMock.mockResolvedValue({ script: "check", state: "running" });

    render(() => <Inspector />);

    const region = await screen.findByRole("region", { name: "Scripts" });
    const header = within(region).getByRole("button", { name: /Scripts/u });
    expect(header.getAttribute("aria-expanded")).toBe("true");
    expect(header.textContent).toContain("1 running");
    expect(within(region).getByText("server")).toBeTruthy();
    expect(within(region).getByText("Exit 1")).toBeTruthy();
    expect(
      region.querySelector('[data-running="true"]')?.textContent
    ).toContain("server");

    // Still visible when switching to Context tab.
    await fireEvent.click(screen.getByRole("tab", { name: "Context" }));
    flush();
    expect(screen.getByRole("region", { name: "Scripts" })).toBeTruthy();

    // Clicking Run starts the script in the background; clicking Stop stops a running one.
    await fireEvent.click(
      within(region).getByRole("button", { name: "Run check" })
    );
    await waitFor(() => {
      expect(controlScriptMock).toHaveBeenCalledWith(WS, "check", "start");
    });

    controlScriptMock.mockResolvedValue({ script: "server", state: "idle" });
    await fireEvent.click(
      within(region).getByRole("button", { name: "Stop server" })
    );
    await waitFor(() => {
      expect(controlScriptMock).toHaveBeenCalledWith(WS, "server", "stop");
    });

    // Clicking the script row opens the terminal drawer focused on that script's named terminal.
    await fireEvent.click(
      within(region).getByRole("button", { name: /server.*pnpm dev/u })
    );
    await waitFor(() => {
      expect(isTerminalDrawerOpen(WS)).toBe(true);
    });
    expect(activeTerminalIdFor(WS)).toBe(`script:${WS}:server`);
  });
});
