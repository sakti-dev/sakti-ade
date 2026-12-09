import { fireEvent, render } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { describe, expect, it } from "vitest";

import {
  connectChatRuntime,
  resetChat,
} from "~/domains/chat/stores/chat-store";
import type { WsClient } from "~/shared/lib/ws-client";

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

  it("renders diff stats + unified diff body for edit tools and line numbers for read tools", async () => {
    const editPart: ToolCallPart = {
      input: {
        filePath: "src/app.ts",
        new_string: "const a = 2;\nconst b = 3;",
        old_string: "const a = 1;",
      },
      status: "done",
      toolCallId: "e-diff",
      toolName: "edit",
      type: "tool_call",
    };
    const editRender = render(() => <ToolLine part={editPart} />);
    const stats = editRender.getByTestId("tool-diff-stats");
    expect(stats.textContent).toContain("+2");
    expect(stats.textContent).toContain("-1");
    await fireEvent.click(editRender.getByRole("button"));
    await flush();
    expect(editRender.getByTestId("tool-diff-body").textContent).toContain(
      "Open diff"
    );

    const readPart: ToolCallPart = {
      input: { StartLine: 10, filePath: "src/app.ts" },
      result: "const x = 1;\nconst y = 2;",
      status: "done",
      toolCallId: "r-lines",
      toolName: "read",
      type: "tool_call",
    };
    const readRender = render(() => <ToolLine part={readPart} />);
    await fireEvent.click(readRender.getByRole("button"));
    await flush();
    const readBody = readRender.getByTestId("tool-read-body");
    expect(readBody.textContent).toContain("10");
    expect(readBody.textContent).toContain("const x = 1;");
  });

  it("classifies codedb as search and renders external MCP server pills", async () => {
    const codedbPart: ToolCallPart = {
      input: { name: "PermissionSelector" },
      result: "apps/desktop/src/chat-view.tsx:10:const PermissionSelector",
      status: "done",
      toolCallId: "cdb-1",
      toolName: "mcp__codedb__codedb_explain",
      type: "tool_call",
    };
    const codedbRender = render(() => <ToolLine part={codedbPart} />);
    expect(codedbRender.container.textContent).toContain("Explained");
    expect(codedbRender.container.textContent).toContain("PermissionSelector");
    expect(codedbRender.queryByTestId("tool-mcp-server")).toBeNull();

    const extMcpPart: ToolCallPart = {
      input: { query: "is:open" },
      result: "#142 Fix newline",
      status: "done",
      toolCallId: "mcp-gh",
      toolName: "mcp__github__search_issues",
      type: "tool_call",
    };
    const mcpRender = render(() => <ToolLine part={extMcpPart} />);
    expect(mcpRender.getByTestId("tool-mcp-server").textContent).toBe("github");
    await fireEvent.click(mcpRender.getByRole("button"));
    await flush();
    expect(mcpRender.getByTestId("tool-mcp-body").textContent).toContain(
      "External MCP · github"
    );
  });

  it("streams live explore subagent parts in compact mode and auto-collapses when done", async () => {
    resetChat();
    let emitEvent: ((event: unknown) => void) | undefined;
    const mockWs: WsClient = {
      connect: () => {},
      disconnect: () => {},
      getLastSeq: () => 0,
      getState: () => "connected",
      onEvent: (cb) => {
        emitEvent = cb as (event: unknown) => void;
        return () => {};
      },
      onStateChange: () => () => {},
      send: () => true,
      setLastSeq: () => {},
      subscribe: () => true,
    };
    connectChatRuntime(mockWs, "http://127.0.0.1:4000", "tok");

    const runningPart: ToolCallPart = {
      input: { cwd: "/tmp/t3code", task: "Inspect V2ItemInspector" },
      status: "running",
      toolCallId: "exp-1",
      toolName: "mcp__sakti__explore",
      type: "tool_call",
    };
    const { getByTestId, queryByTestId } = render(() => (
      <ToolLine part={runningPart} />
    ));

    expect(getByTestId("explore-subagent-card").textContent).toContain(
      "Exploring"
    );
    expect(getByTestId("explore-cwd-pill").textContent).toBe("/tmp/t3code");
    expect(getByTestId("explore-subagent-body")).toBeTruthy();

    emitEvent?.({
      blockId: "exp-1:tc",
      codedbActive: true,
      exploreId: "e-1",
      harnessLabel: "Mistral Vibe",
      modelLabel: "DeepSeek 4.1",
      payload: {
        kind: "tool_call",
        rawInput: { name: "V2ItemInspector" },
        status: "completed",
        toolCallId: "sub-tc-1",
        toolName: "mcp__codedb__codedb_explain",
      },
      settled: true,
      status: "running",
      targetCwd: "/tmp/t3code",
      task: "Inspect V2ItemInspector",
      toolCallId: "exp-1",
      type: "explore.update",
      workspaceId: "sakti-code:plan",
    });
    await flush();

    expect(getByTestId("explore-codedb-pill").textContent).toBe("codedb");
    expect(getByTestId("explore-subagent-body").textContent).toContain(
      "Explained"
    );

    const donePart: ToolCallPart = {
      input: { cwd: "/tmp/t3code", task: "Inspect V2ItemInspector" },
      result: JSON.stringify({
        codedbActive: true,
        durationMs: 1200,
        summary: "Found V2ItemInspector in apps/web/src/components/chat.",
        targetCwd: "/tmp/t3code",
      }),
      status: "done",
      toolCallId: "exp-2",
      toolName: "mcp__sakti__explore",
      type: "tool_call",
    };
    const doneRender = render(() => <ToolLine part={donePart} />);
    expect(doneRender.container.textContent).toContain("Explored");
    expect(doneRender.queryByTestId("explore-subagent-body")).toBeNull();
    expect(queryByTestId("explore-subagent-body")).toBeTruthy();
  });
});
