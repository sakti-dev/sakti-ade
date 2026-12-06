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
import { resetTabs } from "~/domains/tabs/stores/tabs-store";
import {
  setActiveWorkspaceId,
  setProjectWorkspaces,
} from "~/domains/workspace/stores/workspace-store";

import { Inspector } from "../components/inspector";
import { resetFilesState, setActivePane } from "../stores/inspector-store";

const fetchTreeMock = vi.hoisted(() => vi.fn());

vi.mock("~/shared/lib/server-api", async (importOriginal) => {
  const actual =
    await importOriginal<typeof import("~/shared/lib/server-api")>();
  return {
    ...actual,
    fetchWorkspaceFileSearch: async () => null,
    fetchWorkspaceFileTree: (...args: unknown[]) => fetchTreeMock(...args),
  };
});

const WS = "sakti-code:plan";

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
  reviewRound: 0,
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
    resetFilesState();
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

  it("renders the Standard Memory context by default without mode-switch buttons", async () => {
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
  });

  it("follows the global memory mode without offering a switch inside Context", async () => {
    setMemoryMode("observational");
    flush();
    render(() => <Inspector />);

    await fireEvent.click(screen.getByRole("tab", { name: "Context" }));

    const context = screen.getByLabelText("Context");
    expect(within(context).getByLabelText("Observational Memory")).toBeTruthy();
    expect(within(context).getByText("MESSAGES")).toBeTruthy();
    expect(within(context).getByText("OBSERVATIONS")).toBeTruthy();
    expect(
      within(context).queryByRole("button", { name: "Standard Memory" })
    ).toBeNull();
    expect(
      within(context).queryByRole("button", { name: "Observational Memory" })
    ).toBeNull();
  });

  it("expands and collapses a payload entry", async () => {
    render(() => <Inspector />);

    await fireEvent.click(screen.getByRole("tab", { name: "Context" }));

    const context = screen.getByLabelText("Context");
    const payloadHead = within(context).getByRole("button", {
      name: /SYSTEM/u,
    });

    expect(payloadHead.getAttribute("aria-expanded")).toBe("false");

    await fireEvent.click(payloadHead);
    expect(payloadHead.getAttribute("aria-expanded")).toBe("true");
    expect(
      within(context).getByText(
        '{"role":"system","content":"You are Sakti Code, a desktop coding agent..."}'
      )
    ).toBeTruthy();
  });
});
