import type { ServerEvent, WorkspaceRowDto } from "@sakti-code/server";
import { fireEvent, render, screen, within } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { setActiveProjectId } from "~/domains/project/stores/project-store";
import {
  setActiveWorkspaceId,
  setProjectWorkspaces,
} from "~/domains/workspace/stores/workspace-store";
import type { WsClient } from "~/shared/lib/ws-client";

import { ScriptRunnerView } from "../components/script-runner-view";
import { connectScriptsRuntime, resetScripts } from "../stores/scripts-store";

const WS = "sakti-code:plan";

const controlScriptMock = vi.hoisted(() => vi.fn());

vi.mock("~/shared/lib/server-api", () => ({
  controlScript: (...args: unknown[]) => controlScriptMock(...args),
  fetchWorkspaceScripts: () => Promise.resolve(null),
}));

const planRow: WorkspaceRowDto = {
  branch: null,
  id: WS,
  kind: "plan",
  baseBranch: null,
  goal: null,
  overridesProfile: false,
  pendingApproval: null,
  phase: "done",
  verifyRound: 0,
  specSummary: null,
  name: "Plan",
  projectId: "sakti-code",
  status: "todo",
  worktreePath: "/tmp/sakti",
};

const createMockWsClient = () => {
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
    emit: (event: ServerEvent) => {
      for (const listener of listeners) {
        listener(event);
      }
    },
  };
};

describe(ScriptRunnerView, () => {
  beforeEach(() => {
    controlScriptMock.mockReset();
    resetScripts();
    setProjectWorkspaces("sakti-code", [planRow]);
    setActiveProjectId("sakti-code");
    setActiveWorkspaceId(WS);
    flush();
  });

  it("renders the script name, idle state, and the three controls", () => {
    render(() => <ScriptRunnerView scriptName="server" />);

    const region = screen.getByRole("region", {
      name: "Script runner: server",
    });
    expect(within(region).getByText("server")).toBeTruthy();
    expect(within(region).getByText("Stopped")).toBeTruthy();
    for (const action of ["Start", "Stop", "Restart"]) {
      expect(
        within(region).getByRole("button", { name: `${action} server` })
      ).toBeTruthy();
    }
    expect(screen.getByText(/No output yet/)).toBeTruthy();
  });

  it("shows streamed output and the running state as WS events arrive", () => {
    const mock = createMockWsClient();
    connectScriptsRuntime(mock.client);

    render(() => <ScriptRunnerView scriptName="server" />);

    mock.emit({
      data: "vite ready on :5173\n",
      script: "server",
      stream: "stdout",
      type: "script.output",
      workspaceId: WS,
    });
    flush();

    expect(screen.getByLabelText("server output").textContent).toContain(
      "vite ready on :5173"
    );
    expect(screen.getByText("Running")).toBeTruthy();
  });

  it("shows the exit code once the script exits", () => {
    const mock = createMockWsClient();
    connectScriptsRuntime(mock.client);

    render(() => <ScriptRunnerView scriptName="server" />);

    mock.emit({
      exitCode: 2,
      script: "server",
      state: "exited",
      type: "script.status",
      workspaceId: WS,
    });
    flush();

    expect(screen.getByText(/exit 2/)).toBeTruthy();
    expect(screen.getByText(/Exited/u)).toBeTruthy();
  });

  it("dispatches control commands for the active workspace", async () => {
    controlScriptMock.mockResolvedValue({ script: "server", state: "running" });

    render(() => <ScriptRunnerView scriptName="server" />);

    await fireEvent.click(screen.getByRole("button", { name: "Start server" }));
    await fireEvent.click(screen.getByRole("button", { name: "Stop server" }));
    await fireEvent.click(
      screen.getByRole("button", { name: "Restart server" })
    );

    await Promise.resolve();
    expect(controlScriptMock.mock.calls.map((call) => call[2])).toStrictEqual([
      "start",
      "stop",
      "restart",
    ]);
    for (const call of controlScriptMock.mock.calls) {
      expect(call[0]).toBe(WS);
      expect(call[1]).toBe("server");
    }
  });
});
