import type {
  FileContentDto,
  FileDiffDto,
  WorkspaceRowDto,
} from "@sakti-code/server";
import { fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { setActiveProjectId } from "~/domains/project/stores/project-store";
import { openFileTab, resetTabs } from "~/domains/tabs/stores/tabs-store";
import {
  setActiveWorkspaceId,
  setProjectWorkspaces,
} from "~/domains/workspace/stores/workspace-store";

import { FileViewer } from "../components/file-viewer";
import { TabContent } from "../components/tab-content";

const fetchContentMock = vi.hoisted(() => vi.fn());
const fetchDiffMock = vi.hoisted(() => vi.fn());

vi.mock("~/shared/lib/server-api", async (importOriginal) => {
  const actual =
    await importOriginal<typeof import("~/shared/lib/server-api")>();
  return {
    ...actual,
    fetchWorkspaceFileContent: (...args: unknown[]) =>
      fetchContentMock(...args),
    fetchWorkspaceFileDiff: (...args: unknown[]) => fetchDiffMock(...args),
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

const content: FileContentDto = {
  absolutePath: "/tmp/sakti/src/app.ts",
  binary: false,
  content: "const a = 1;\nconst b = 2;\nconst c = 3;\n",
  lineCount: 3,
  path: "src/app.ts",
  size: 36,
  tooLarge: false,
};

const workingDiff: FileDiffDto = {
  additions: 1,
  baseBranch: null,
  deletions: 1,
  path: "src/app.ts",
  scope: "working",
  unified: [
    "diff --git a/src/app.ts b/src/app.ts",
    "@@ -1,3 +1,3 @@",
    " const a = 1;",
    "-const b = 2;",
    "+const b = 20;",
    " const c = 3;",
  ].join("\n"),
  workspaceId: WS,
};

const emptyDiff = (scope: "branch" | "working"): FileDiffDto => ({
  ...workingDiff,
  additions: 0,
  deletions: 0,
  scope,
  unified: "",
});

describe(FileViewer, () => {
  beforeEach(() => {
    fetchContentMock.mockReset();
    fetchDiffMock.mockReset();
    fetchContentMock.mockResolvedValue(content);
    fetchDiffMock.mockImplementation(
      (_workspaceId: string, _path: string, scope: "branch" | "working") =>
        scope === "working" ? workingDiff : emptyDiff("branch")
    );
    resetTabs();
    setProjectWorkspaces("sakti-code", [planRow]);
    setActiveProjectId("sakti-code");
    setActiveWorkspaceId(WS);
    flush();
  });

  afterEach(() => {
    resetTabs();
    delete window.saktiDesktop;
    flush();
  });

  it("renders read-only numbered code highlighted at the searched line", async () => {
    render(() => (
      <FileViewer
        path="src/app.ts"
        request={() => ({ line: 2, nonce: 1, view: "file" })}
      />
    ));

    await waitFor(() => {
      expect(document.querySelector('[data-line="2"]')).toBeTruthy();
    });
    flush();

    expect(screen.getByLabelText("File src/app.ts")).toBeTruthy();
    const secondLine = document.querySelector('[data-line="2"]');
    expect(secondLine?.getAttribute("data-highlighted")).toBe("true");
    expect(
      document
        .querySelector('[data-line="1"]')
        ?.getAttribute("data-highlighted")
    ).toBe("false");
    expect(secondLine?.textContent).toContain("const b = 2;");
    // No textarea/input: the viewer is read-only.
    expect(document.querySelector("textarea")).toBeNull();
  });

  it("switches between File and Diff views when changes exist", async () => {
    render(() => <FileViewer path="src/app.ts" />);

    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Diff" })).toBeTruthy();
    });
    flush();

    const fileToggle = screen.getByRole("button", { name: "File" });
    const diffToggle = screen.getByRole("button", { name: "Diff" });
    expect(fileToggle.getAttribute("aria-pressed")).toBe("true");

    await fireEvent.click(diffToggle);
    flush();

    expect(diffToggle.getAttribute("aria-pressed")).toBe("true");
    expect(document.querySelector('[data-component="file-diff"]')).toBeTruthy();
    const added = document.querySelector('[data-kind="add"]');
    expect(added?.textContent).toBe("+const b = 20;");
    const removed = document.querySelector('[data-kind="remove"]');
    expect(removed?.textContent).toBe("-const b = 2;");
    const hunk = document.querySelector('[data-kind="hunk"]');
    expect(hunk?.textContent).toContain("@@");

    await fireEvent.click(fileToggle);
    flush();
    expect(document.querySelector('[data-component="file-code"]')).toBeTruthy();
  });

  it("opens the file in the external editor through the preload bridge", async () => {
    const openInEditor = vi.fn().mockResolvedValue({ ok: true });
    window.saktiDesktop = {
      openInEditor,
      pickFolder: async () => null,
    };

    render(() => <FileViewer path="src/app.ts" />);
    await waitFor(() => {
      expect(document.querySelector('[data-line="1"]')).toBeTruthy();
    });
    flush();

    await fireEvent.click(
      screen.getByRole("button", { name: "Open in External Editor" })
    );
    flush();

    expect(openInEditor).toHaveBeenCalledWith("/tmp/sakti/src/app.ts");
  });

  it("reports a binary file instead of rendering its bytes", async () => {
    fetchContentMock.mockResolvedValue({
      ...content,
      binary: true,
      content: "",
    });

    render(() => <FileViewer path="src/app.ts" />);

    await waitFor(() => {
      expect(screen.getByText("Binary file — no preview.")).toBeTruthy();
    });
  });

  it("replaces the placeholder in TabContent with the file viewer", async () => {
    render(() => <TabContent />);

    openFileTab("src/app.ts");
    flush();

    await waitFor(() => {
      expect(screen.getByLabelText("File src/app.ts")).toBeTruthy();
    });
    expect(screen.queryByText(/will appear here/u)).toBeNull();
  });
});
