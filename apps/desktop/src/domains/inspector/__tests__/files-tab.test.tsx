import type {
  FileSearchResultDto,
  ServerEvent,
  WorkspaceFileTreeDto,
  WorkspaceRowDto,
} from "@sakti-code/server";
import {
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  connectFilesRefresh,
  disconnectFilesRefresh,
  resetFilesState,
} from "~/domains/inspector/stores/inspector-store";
import { setActiveProjectId } from "~/domains/project/stores/project-store";
import { fileTabRequest, resetTabs } from "~/domains/tabs/stores/tabs-store";
import {
  setActiveWorkspaceId,
  setProjectWorkspaces,
} from "~/domains/workspace/stores/workspace-store";
import type { WsClient } from "~/shared/lib/ws-client";

import { FilesPane } from "../components/files-pane";

const fetchTreeMock = vi.hoisted(() => vi.fn());
const fetchSearchMock = vi.hoisted(() => vi.fn());

vi.mock("~/shared/lib/server-api", async (importOriginal) => {
  const actual =
    await importOriginal<typeof import("~/shared/lib/server-api")>();
  return {
    ...actual,
    fetchWorkspaceFileSearch: (...args: unknown[]) => fetchSearchMock(...args),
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
  verifyRound: 0,
  specSummary: null,
  status: "todo",
  worktreePath: "/tmp/sakti",
};

const tree: WorkspaceFileTreeDto = {
  files: [
    { path: "PRODUCT.md", status: null },
    { path: "src/app.ts", status: "M" },
    { path: "src/fresh.ts", status: "U" },
  ],
  folders: [{ changedCount: 2, path: "src" }],
  isGit: true,
  root: "/tmp/sakti",
  workspaceId: WS,
};

const searchResult: FileSearchResultDto = {
  groups: [
    {
      matches: [
        { column: 7, line: 2, preview: "const needle = 1;" },
        { column: 4, line: 9, preview: "// needle again" },
      ],
      path: "src/app.ts",
    },
  ],
  query: "needle",
  truncated: false,
  workspaceId: WS,
};

const makeClient = (): {
  client: WsClient;
  emit: (event: ServerEvent) => void;
} => {
  const listeners: ((event: ServerEvent) => void)[] = [];
  return {
    client: {
      onEvent: (listener: (event: ServerEvent) => void) => {
        listeners.push(listener);
        return () => {
          listeners.splice(listeners.indexOf(listener), 1);
        };
      },
    } as unknown as WsClient,
    emit: (event: ServerEvent) => {
      for (const listener of listeners) {
        listener(event);
      }
    },
  };
};

const waitForTree = async () => {
  await waitFor(() => {
    expect(fetchTreeMock).toHaveBeenCalled();
  });
  flush();
};

describe(FilesPane, () => {
  beforeEach(() => {
    fetchTreeMock.mockReset();
    fetchSearchMock.mockReset();
    fetchTreeMock.mockResolvedValue(tree);
    fetchSearchMock.mockResolvedValue(searchResult);
    resetFilesState();
    resetTabs();
    setProjectWorkspaces("sakti-code", [planRow]);
    setActiveProjectId("sakti-code");
    setActiveWorkspaceId(WS);
    flush();
  });

  afterEach(() => {
    disconnectFilesRefresh();
    resetFilesState();
    resetTabs();
    flush();
  });

  it("renders the server file tree with git status flags in Names mode", async () => {
    render(() => <FilesPane />);
    await waitForTree();

    expect(fetchTreeMock).toHaveBeenCalledWith(WS);
    expect(screen.getByRole("button", { name: "Names" })).toBeTruthy();
    expect(screen.getByLabelText("Find files")).toBeTruthy();
    expect(screen.getByRole("button", { name: "PRODUCT.md" })).toBeTruthy();

    // Folders start collapsed (VS Code behavior) and carry their changed-descendant count.
    const srcFolder = screen
      .getAllByRole("treeitem")
      .find((item) => item.getAttribute("aria-label") === "src");
    expect(srcFolder?.getAttribute("aria-expanded")).toBe("false");
    expect(srcFolder?.textContent).toContain("2");
    expect(screen.queryByRole("button", { name: "app.ts" })).toBeNull();

    // Expanding the folder reveals its children with git status flags.
    await fireEvent.click(within(srcFolder as HTMLElement).getByRole("button"));
    flush();
    expect(srcFolder?.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByRole("button", { name: "app.ts" }).textContent).toBe(
      "app.tsM"
    );
    expect(screen.getByRole("button", { name: "fresh.ts" }).textContent).toBe(
      "fresh.tsU"
    );

    // Collapsing the folder hides its children while keeping the folder row intact.
    await fireEvent.click(within(srcFolder as HTMLElement).getByRole("button"));
    flush();
    expect(srcFolder?.getAttribute("aria-expanded")).toBe("false");
    expect(
      screen
        .getAllByRole("treeitem")
        .find((item) => item.getAttribute("aria-label") === "src")
    ).toBeTruthy();
    expect(screen.queryByRole("button", { name: "app.ts" })).toBeNull();
  });

  it("filters the tree to changed files with the Changes pill", async () => {
    render(() => <FilesPane />);
    await waitForTree();

    await fireEvent.click(screen.getByRole("button", { name: /Changes/u }));
    flush();

    expect(screen.getByRole("button", { name: "app.ts" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "fresh.ts" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "PRODUCT.md" })).toBeNull();

    await fireEvent.click(screen.getByRole("button", { name: /Changes/u }));
    flush();
    expect(screen.getByRole("button", { name: "PRODUCT.md" })).toBeTruthy();
  });

  it("opens the file tab when a file is clicked", async () => {
    render(() => <FilesPane />);
    await waitForTree();

    await fireEvent.click(screen.getByRole("button", { name: "PRODUCT.md" }));
    flush();

    expect(fileTabRequest("file:PRODUCT.md")).toMatchObject({ view: "file" });
  });

  it("searches file contents in Contents mode and opens the hit at its line", async () => {
    render(() => <FilesPane />);
    await waitForTree();

    await fireEvent.click(screen.getByRole("button", { name: "Contents" }));
    flush();
    expect(screen.getByLabelText("Find in files")).toBeTruthy();

    const input = screen.getByLabelText("Find in files") as HTMLInputElement;
    await fireEvent.input(input, { target: { value: "needle" } });

    await waitFor(() => {
      expect(fetchSearchMock).toHaveBeenCalledWith(WS, "needle");
    });
    flush();

    const hits = screen.getAllByRole("button", { name: /needle/u });
    expect(hits).toHaveLength(2);
    expect(within(hits[0] as HTMLElement).getByText("2:7")).toBeTruthy();

    await fireEvent.click(hits[1] as HTMLElement);
    flush();

    expect(fileTabRequest("file:src/app.ts")).toMatchObject({
      line: 9,
      view: "file",
    });
  });

  it("refreshes the tree when a turn ends", async () => {
    const { client, emit } = makeClient();
    connectFilesRefresh(client);

    render(() => <FilesPane />);
    await waitForTree();
    const before = fetchTreeMock.mock.calls.length;

    emit({
      seq: 1,
      status: "completed",
      turnId: "turn-1",
      type: "turn.end",
      workspaceId: WS,
    });

    await waitFor(() => {
      expect(fetchTreeMock.mock.calls.length).toBeGreaterThan(before);
    });
  });

  it("refreshes the tree when a file-mutating tool call settles", async () => {
    const { client, emit } = makeClient();
    connectFilesRefresh(client);

    render(() => <FilesPane />);
    await waitForTree();
    const before = fetchTreeMock.mock.calls.length;

    // Pending edits and read-only tools must not trigger a re-read.
    emit({
      blockId: "block-1",
      payload: {
        kind: "tool_call",
        status: "pending",
        title: "Edit src/app.ts",
        toolCallId: "tool-1",
        toolKind: "edit",
        toolName: "edit",
      },
      seq: 1,
      settled: false,
      turnId: "turn-1",
      type: "acp.update",
      workspaceId: WS,
    });
    flush();
    expect(fetchTreeMock.mock.calls.length).toBe(before);

    emit({
      blockId: "block-1",
      payload: {
        kind: "tool_call",
        status: "completed",
        title: "Edit src/app.ts",
        toolCallId: "tool-1",
        toolKind: "edit",
        toolName: "edit",
      },
      seq: 2,
      settled: true,
      turnId: "turn-1",
      type: "acp.update",
      workspaceId: WS,
    });

    await waitFor(() => {
      expect(fetchTreeMock.mock.calls.length).toBeGreaterThan(before);
    });
  });
});
