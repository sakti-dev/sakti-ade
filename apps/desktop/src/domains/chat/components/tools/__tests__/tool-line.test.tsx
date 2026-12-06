import { fireEvent, render } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { describe, expect, it } from "vitest";

import type { ToolCallPart } from "../shared";
import { ToolLine } from "../tool-line";

const makeTool = (overrides: Partial<ToolCallPart>): ToolCallPart => ({
  input: {},
  status: "done",
  toolCallId: "tc-1",
  toolName: "other",
  type: "tool_call",
  ...overrides,
});

describe("ToolLine (Orca tool call port)", () => {
  it("renders command tools with Ran verb, unwrapped command, exit badge, and expandable output", () => {
    const part = makeTool({
      details: { acpKind: "execute", exitCode: 2 },
      input: { command: '/bin/bash -lc "ls -la /repo"' },
      result: "fileA\nfileB",
      toolName: "bash",
    });

    const { container } = render(() => <ToolLine part={part} />);
    const row = container.querySelector(
      '[data-component="tool-summary-row"]'
    ) as HTMLButtonElement;
    expect(row.textContent).toContain("Ran");
    expect(row.textContent).toContain("ls -la /repo");
    expect(row.textContent).toContain("exit 2");

    fireEvent.click(row);
    flush();
    expect(container.querySelector("pre")?.textContent).toContain(
      "fileA\nfileB"
    );
  });

  it("renders file read and edit basenames while keeping full path in title", () => {
    const readPart = makeTool({
      input: { file_path: "/home/user/repo/src/index.ts" },
      toolName: "read_file",
    });
    const editPart = makeTool({
      input: { filePath: "/home/user/repo/src/app.tsx" },
      status: "running",
      toolName: "search_replace",
    });

    const r = render(() => <ToolLine part={readPart} />);
    expect(r.container.textContent).toContain("Read");
    expect(r.container.textContent).toContain("index.ts");
    expect(
      r.container
        .querySelector('[data-slot="summary-main"]')
        ?.getAttribute("title")
    ).toBe("/home/user/repo/src/index.ts");

    const e = render(() => <ToolLine part={editPart} />);
    expect(e.container.textContent).toContain("Editing");
    expect(e.container.textContent).toContain("app.tsx");
  });

  it("handles search, list, webfetch, subagent, mcp, and legacy 'other' without 'Used other'", () => {
    const grepPart = makeTool({
      input: { pattern: "SessionTurn" },
      toolName: "grep",
    });
    const listPart = makeTool({
      input: { directory: "apps/desktop" },
      toolName: "find_files",
    });
    const fetchPart = makeTool({
      input: { url: "https://example.com/docs" },
      toolName: "webfetch",
    });
    const mcpPart = makeTool({
      input: { query: "issue-42" },
      toolName: "mcp__github__get_issue",
    });
    const emptyLegacy = makeTool({ input: { title: "" }, toolName: "other" });

    expect(
      render(() => <ToolLine part={grepPart} />).container.textContent
    ).toContain("Searched");
    expect(
      render(() => <ToolLine part={listPart} />).container.textContent
    ).toContain("Listed");
    expect(
      render(() => <ToolLine part={fetchPart} />).container.textContent
    ).toContain("example.com/docs");
    expect(
      render(() => <ToolLine part={mcpPart} />).container.textContent
    ).toContain("github: get issue");
    const legacyText = render(() => <ToolLine part={emptyLegacy} />).container
      .textContent;
    expect(legacyText).not.toContain("Used other");
    expect(legacyText).toContain("Tool call");
  });
});
