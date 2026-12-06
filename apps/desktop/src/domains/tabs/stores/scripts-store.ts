import type {
  ScriptLaunchDto,
  ScriptState,
  ScriptStateDto,
} from "@sakti-code/server";
import { createSignal, flush } from "solid-js";

import { controlScript, fetchWorkspaceScripts } from "~/shared/lib/server-api";
import type { WsClient } from "~/shared/lib/ws-client";

export interface ScriptRuntimeState {
  exitCode?: number;
  output: string;
  state: ScriptState;
}

const MAX_OUTPUT_CHARS = 200_000;

const stateKey = (workspaceId: string, scriptName: string): string =>
  `${workspaceId}\u0000${scriptName}`;

const [scriptsByWorkspace, setScriptsByWorkspace] = createSignal<
  Record<string, readonly ScriptLaunchDto[]>
>({});
const [runtimeStates, setRuntimeStates] = createSignal<
  Record<string, ScriptRuntimeState>
>({});

let unsubscribe: (() => void) | null = null;

/** Route `script.output` / `script.status` WS events into the store. */
export const connectScriptsRuntime = (client: WsClient): void => {
  unsubscribe?.();
  unsubscribe = client.onEvent((event) => {
    if (event.type === "script.output") {
      setRuntimeStates((prev) => {
        const key = stateKey(event.workspaceId, event.script);
        const current = prev[key];
        const merged = (current?.output ?? "") + event.data;
        return {
          ...prev,
          [key]: {
            exitCode: current?.exitCode,
            output:
              merged.length > MAX_OUTPUT_CHARS
                ? merged.slice(-MAX_OUTPUT_CHARS)
                : merged,
            state: current?.state ?? "running",
          },
        };
      });
      return;
    }
    if (event.type === "script.status") {
      setRuntimeStates((prev) => {
        const key = stateKey(event.workspaceId, event.script);
        return {
          ...prev,
          [key]: {
            exitCode: event.exitCode,
            output: prev[key]?.output ?? "",
            state: event.state,
          },
        };
      });
    }
  });
};

export const disconnectScriptsRuntime = (): void => {
  unsubscribe?.();
  unsubscribe = null;
};

export const scriptsForWorkspace = (
  workspaceId: string
): readonly ScriptLaunchDto[] => scriptsByWorkspace()[workspaceId] ?? [];

export const scriptRuntimeState = (
  workspaceId: string,
  scriptName: string
): ScriptRuntimeState | undefined =>
  runtimeStates()[stateKey(workspaceId, scriptName)];

const mergeServerState = (workspaceId: string, state: ScriptStateDto): void => {
  setRuntimeStates((prev) => {
    const key = stateKey(workspaceId, state.script);
    return {
      ...prev,
      [key]: {
        exitCode: state.exitCode,
        output: prev[key]?.output ?? "",
        state: state.state,
      },
    };
  });
};

const applyOptimisticState = (
  workspaceId: string,
  scriptName: string,
  state: ScriptState
): void => {
  setRuntimeStates((prev) => {
    const key = stateKey(workspaceId, scriptName);
    return {
      ...prev,
      [key]: { exitCode: undefined, output: prev[key]?.output ?? "", state },
    };
  });
};

export const refreshScripts = async (workspaceId: string): Promise<void> => {
  const dto = await fetchWorkspaceScripts(workspaceId);
  if (!dto) {
    return;
  }
  flush(() => {
    setScriptsByWorkspace((prev) => ({ ...prev, [workspaceId]: dto.scripts }));
    for (const state of dto.states) {
      mergeServerState(workspaceId, state);
    }
  });
};

export const startScript = async (
  workspaceId: string,
  scriptName: string
): Promise<void> => {
  applyOptimisticState(workspaceId, scriptName, "running");
  const result = await controlScript(workspaceId, scriptName, "start");
  if (result === null) {
    applyOptimisticState(workspaceId, scriptName, "idle");
    return;
  }
  mergeServerState(workspaceId, result);
};

export const stopScript = async (
  workspaceId: string,
  scriptName: string
): Promise<void> => {
  applyOptimisticState(workspaceId, scriptName, "idle");
  const result = await controlScript(workspaceId, scriptName, "stop");
  if (result !== null) {
    mergeServerState(workspaceId, result);
  }
};

export const restartScript = async (
  workspaceId: string,
  scriptName: string
): Promise<void> => {
  applyOptimisticState(workspaceId, scriptName, "running");
  const result = await controlScript(workspaceId, scriptName, "restart");
  if (result === null) {
    applyOptimisticState(workspaceId, scriptName, "idle");
    return;
  }
  mergeServerState(workspaceId, result);
};

export const resetScripts = (): void => {
  flush(() => {
    setScriptsByWorkspace({});
    setRuntimeStates({});
  });
};
