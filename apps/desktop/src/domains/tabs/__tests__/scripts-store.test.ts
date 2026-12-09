import type { ServerEvent } from "@sakti-code/server";
import { flush } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { WsClient } from "~/shared/lib/ws-client";

import {
  connectScriptsRuntime,
  disconnectScriptsRuntime,
  refreshScripts,
  resetScripts,
  scriptRuntimeState,
  scriptsForWorkspace,
  startScript,
  stopScript,
} from "../stores/scripts-store";

const WS = "sakti-code:plan";
const OTHER = "other-project:plan";

const controlScriptMock = vi.hoisted(() => vi.fn());
const fetchScriptsMock = vi.hoisted(() => vi.fn());

vi.mock("~/shared/lib/server-api", () => ({
  controlScript: (...args: unknown[]) => controlScriptMock(...args),
  fetchWorkspaceScripts: (...args: unknown[]) => fetchScriptsMock(...args),
}));

interface MockWs {
  client: WsClient;
  emit: (event: ServerEvent) => void;
}

const createMockWsClient = (): MockWs => {
  const listeners = new Set<(event: ServerEvent) => void>();
  return {
    client: {
      onEvent: (listener: (event: ServerEvent) => void) => {
        listeners.add(listener);
        return () => {
          listeners.delete(listener);
        };
      },
    } as unknown as WsClient,
    emit: (event) => {
      for (const listener of listeners) {
        listener(event);
      }
    },
  };
};

describe("scripts store", () => {
  beforeEach(() => {
    controlScriptMock.mockReset();
    fetchScriptsMock.mockReset();
    resetScripts();
    disconnectScriptsRuntime();
  });

  it("starts empty and keeps declarations per workspace", () => {
    expect(scriptsForWorkspace(WS)).toStrictEqual([]);
  });

  it("hydrates scripts and states from the server", async () => {
    fetchScriptsMock.mockResolvedValue({
      scripts: [
        { command: "echo hi", name: "hello" },
        { command: "vite", name: "server" },
      ],
      states: [
        { exitCode: 0, script: "hello", state: "exited" },
        { script: "server", state: "idle" },
      ],
      workspaceId: WS,
    });

    await refreshScripts(WS);
    flush();

    expect(scriptsForWorkspace(WS).map((script) => script.name)).toStrictEqual([
      "hello",
      "server",
    ]);
    expect(scriptRuntimeState(WS, "hello")).toStrictEqual({
      exitCode: 0,
      output: "",
      state: "exited",
    });
    // Other workspaces are untouched.
    expect(scriptRuntimeState(OTHER, "hello")).toBeUndefined();
  });

  it("appends streamed output from WS events and preserves it after exit", () => {
    const mock = createMockWsClient();
    connectScriptsRuntime(mock.client);

    mock.emit({
      data: "line one\n",
      script: "server",
      stream: "stdout",
      type: "script.output",
      workspaceId: WS,
    });
    mock.emit({
      data: "line two\n",
      script: "server",
      stream: "stderr",
      type: "script.output",
      workspaceId: WS,
    });
    flush();

    expect(scriptRuntimeState(WS, "server")).toStrictEqual({
      exitCode: undefined,
      output: "line one\nline two\n",
      state: "running",
    });

    mock.emit({
      exitCode: 3,
      script: "server",
      state: "exited",
      type: "script.status",
      workspaceId: WS,
    });
    flush();

    expect(scriptRuntimeState(WS, "server")?.state).toBe("exited");
    expect(scriptRuntimeState(WS, "server")?.exitCode).toBe(3);
    expect(scriptRuntimeState(WS, "server")?.output).toContain("line two");
  });

  it("ignores output events from other workspaces", () => {
    const mock = createMockWsClient();
    connectScriptsRuntime(mock.client);

    mock.emit({
      data: "other workspace\n",
      script: "server",
      stream: "stdout",
      type: "script.output",
      workspaceId: OTHER,
    });
    flush();

    expect(scriptRuntimeState(WS, "server")).toBeUndefined();
  });

  it("sends start/stop commands and reflects the server's state", async () => {
    connectScriptsRuntime(createMockWsClient().client);
    controlScriptMock.mockImplementation(
      async (_ws: string, _script: string, action: string) =>
        action === "stop"
          ? { script: "server", state: "idle" }
          : { script: "server", state: "running" }
    );

    await startScript(WS, "server");
    flush();
    expect(controlScriptMock).toHaveBeenCalledWith(WS, "server", "start");
    expect(scriptRuntimeState(WS, "server")?.state).toBe("running");

    await stopScript(WS, "server");
    flush();
    expect(controlScriptMock).toHaveBeenCalledWith(WS, "server", "stop");
    expect(scriptRuntimeState(WS, "server")?.state).toBe("idle");
  });

  it("falls back to idle when a control request fails", async () => {
    connectScriptsRuntime(createMockWsClient().client);
    controlScriptMock.mockResolvedValue(null);

    await startScript(WS, "server");
    flush();

    expect(scriptRuntimeState(WS, "server")?.state).toBe("idle");
  });

  it("resets Passed status (exited 0) back to idle after 1 minute", () => {
    vi.useFakeTimers();
    try {
      const mock = createMockWsClient();
      connectScriptsRuntime(mock.client);

      mock.emit({
        exitCode: 0,
        script: "check",
        state: "exited",
        type: "script.status",
        workspaceId: WS,
      });
      flush();

      expect(scriptRuntimeState(WS, "check")?.state).toBe("exited");
      expect(scriptRuntimeState(WS, "check")?.exitCode).toBe(0);

      vi.advanceTimersByTime(60_000);
      flush();

      expect(scriptRuntimeState(WS, "check")?.state).toBe("idle");
      expect(scriptRuntimeState(WS, "check")?.exitCode).toBeUndefined();
    } finally {
      vi.useRealTimers();
    }
  });
});
