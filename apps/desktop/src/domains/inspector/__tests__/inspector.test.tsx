import type { WorkspaceFileTreeDto, WorkspaceRowDto } from "@sakti-code/server";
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
import { setMemoryMode } from "~/domains/settings/stores/settings-store";
import { resetTabs, tabs } from "~/domains/tabs/stores/tabs-store";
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

const fetchTreeMock = vi.hoisted(() => vi.fn());
const fetchContextMock = vi.hoisted(() => vi.fn());

vi.mock("~/shared/lib/server-api", async (importOriginal) => {
  const actual =
    await importOriginal<typeof import("~/shared/lib/server-api")>();
  return {
    ...actual,
    fetchWorkspaceContext: (...args: unknown[]) => fetchContextMock(...args),
    fetchWorkspaceFileSearch: async () => null,
    fetchWorkspaceFileTree: (...args: unknown[]) => fetchTreeMock(...args),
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

const tree: WorkspaceFileTreeDto = {
  files: [
    { path: ".agents/notes.md", status: null },
    { path: "PRODUCT.md", status: null },
    { path: "src/app.ts", status: "M" },
  ],
  folders: [
    { changedCount: 0, path: ".agents" },
    { changedCount: 1, path: "src" },
  ],
  isGit: true,
  root: "/tmp/sakti",
  workspaceId: WS,
};

describe(Inspector, () => {
  beforeEach(() => {
    fetchTreeMock.mockReset();
    fetchTreeMock.mockResolvedValue(tree);
    fetchContextMock.mockReset();
    fetchContextMock.mockResolvedValue(fixtureContext());
    resetFilesState();
    resetContextState();
    resetTabs();
    setProjectWorkspaces("sakti-code", [planRow]);
    setActiveProjectId("sakti-code");
    setActiveWorkspaceId(WS);
    flush();
  });

  afterEach(() => {
    setMemoryMode("standard");
    setActivePane("files");
    resetFilesState();
    resetContextState();
    resetTabs();
    flush();
  });

  it("shows the Files pane by default with the Names/Contents switch and file tree", async () => {
    render(() => <Inspector />);

    const filesTab = screen.getByRole("tab", { name: "Files" });
    const contextTab = screen.getByRole("tab", { name: "Context" });

    expect(filesTab.getAttribute("aria-selected")).toBe("true");
    expect(contextTab.getAttribute("aria-selected")).toBe("false");
    expect(screen.getByRole("button", { name: "Names" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Contents" })).toBeTruthy();
    expect(screen.getByLabelText("Find files")).toBeTruthy();

    await waitFor(() => {
      expect(fetchTreeMock).toHaveBeenCalledWith(WS);
    });
    flush();
    expect(screen.getByText("PRODUCT.md")).toBeTruthy();
    expect(screen.queryByText("MESSAGES")).toBeNull();
  });

  it("filters the file tree from the find input", async () => {
    render(() => <Inspector />);
    await waitFor(() => {
      expect(fetchTreeMock).toHaveBeenCalled();
    });
    flush();

    const input = screen.getByLabelText("Find files") as HTMLInputElement;

    await fireEvent.input(input, { target: { value: "product" } });
    flush();
    expect(screen.getByText("PRODUCT.md")).toBeTruthy();
    expect(screen.queryByText(".agents")).toBeNull();

    await fireEvent.input(input, { target: { value: "nope" } });
    flush();
    expect(screen.getByText("No files match.")).toBeTruthy();
  });

  it("renders the Standard Memory context from the server without mode-switch buttons", async () => {
    render(() => <Inspector />);

    await fireEvent.click(screen.getByRole("tab", { name: "Context" }));

    const context = screen.getByLabelText("Context");
    expect(within(context).getByLabelText("Standard Memory")).toBeTruthy();
    expect(
      within(context).queryByRole("button", { name: "Standard Memory" })
    ).toBeNull();
    expect(
      within(context).queryByRole("button", { name: "Observational Memory" })
    ).toBeNull();
    expect(within(context).queryByLabelText("Memory mode")).toBeNull();

    await waitFor(() => {
      expect(fetchContextMock).toHaveBeenCalledWith(WS);
    });
    await waitFor(() => {
      expect(within(context).getByText("AGENTS.md")).toBeTruthy();
    });
    expect(within(context).getByText("Plan role brief")).toBeTruthy();
    expect(within(context).getByText("USER")).toBeTruthy();
    expect(within(context).getByText("18.4k / 400k")).toBeTruthy();
  });

  it("keeps Standard Memory even when a stale observational mode is requested", async () => {
    setMemoryMode("observational");
    flush();
    render(() => <Inspector />);

    await fireEvent.click(screen.getByRole("tab", { name: "Context" }));

    const context = screen.getByLabelText("Context");
    expect(within(context).getByLabelText("Standard Memory")).toBeTruthy();
    expect(within(context).queryByLabelText("Observational Memory")).toBeNull();
    expect(within(context).queryByText("MESSAGES")).toBeNull();
    expect(within(context).queryByText("OBSERVATIONS")).toBeNull();
  });

  it("expands a discovered System item and opens it in a File tab", async () => {
    render(() => <Inspector />);

    await fireEvent.click(screen.getByRole("tab", { name: "Context" }));

    const context = screen.getByLabelText("Context");
    const payloadHead = await waitFor(() =>
      within(context).getByRole("button", { name: /AGENTS\.md/u })
    );

    expect(payloadHead.getAttribute("aria-expanded")).toBe("false");

    await fireEvent.click(payloadHead);
    expect(payloadHead.getAttribute("aria-expanded")).toBe("true");
    expect(
      within(context).getByText(
        /# Agent Instructions Read PRODUCT\.md before changing behaviour\./u
      )
    ).toBeTruthy();

    await fireEvent.click(
      within(context).getByRole("button", { name: "Open AGENTS.md" })
    );
    flush();
    expect(tabs().some((tab) => tab.id === "file:AGENTS.md")).toBe(true);
  });
});
