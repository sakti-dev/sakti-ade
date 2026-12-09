import type {
  ScriptLaunchDto,
  ScriptMode,
  ScriptState,
  ScriptStateDto,
} from "@sakti-code/server";
import { createSignal, flush } from "solid-js";

import { enqueueScriptToast } from "~/domains/chat/stores/notification-queue-store";
import { controlScript, fetchWorkspaceScripts } from "~/shared/lib/server-api";
import type { WsClient } from "~/shared/lib/ws-client";

const SERVICE_SCRIPT_PATTERN =
  /^(?:dev|serve|start|watch)(?:$|\s|[-_:])/iu;

export const resolveScriptMode = (
  script: Pick<ScriptLaunchDto, "command" | "mode" | "name">
): ScriptMode => {
  if (script.mode === "service" || script.mode === "task") {
    return script.mode;
  }
  if (
    SERVICE_SCRIPT_PATTERN.test(script.name.trim()) ||
    /\b(?:dev|serve|watch)\b/iu.test(script.command)
  ) {
    return "service";
  }
  return "task";
};

export interface ScriptRuntimeState {
  exitCode?: number;
  output: string;
  state: ScriptState;
}

const MAX_OUTPUT_CHARS = 200_000;
const PASSED_BADGE_TIMEOUT_MS = 60_000;

const passedResetTimers = new Map<string, ReturnType<typeof setTimeout>>();

const clearPassedTimer = (key: string): void => {
  const timer = passedResetTimers.get(key);
  if (timer !== undefined) {
    clearTimeout(timer);
    passedResetTimers.delete(key);
  }
};

const schedulePassedReset = (key: string): void => {
  clearPassedTimer(key);
  const timer = setTimeout(() => {
    passedResetTimers.delete(key);
    setRuntimeStates((prev) => {
      const current = prev[key];
      if (!current || current.state !== "exited" || current.exitCode !== 0) {
        return prev;
      }
      return {
        ...prev,
        [key]: { exitCode: undefined, output: current.output, state: "idle" },
      };
    });
  }, PASSED_BADGE_TIMEOUT_MS);
  passedResetTimers.set(key, timer);
};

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
      const key = stateKey(event.workspaceId, event.script);
      clearPassedTimer(key);
      const prevState = runtimeStates()[key]?.state;
      setRuntimeStates((prev) => ({
        ...prev,
        [key]: {
          exitCode: event.exitCode,
          output: prev[key]?.output ?? "",
          state: event.state,
        },
      }));
      if (event.state === "exited" && event.exitCode === 0) {
        schedulePassedReset(key);
      }
      if (prevState === "running" && event.state === "exited") {
        const script = scriptsForWorkspace(event.workspaceId).find(
          (item) => item.name === event.script
        );
        if (script && resolveScriptMode(script) === "task") {
          enqueueScriptToast({
            ...(event.durationMs !== undefined
              ? { durationMs: event.durationMs }
              : {}),
            exitCode: event.exitCode ?? 0,
            scriptName: event.script,
            workspaceId: event.workspaceId,
          });
        }
      }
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
  const key = stateKey(workspaceId, state.script);
  clearPassedTimer(key);
  setRuntimeStates((prev) => {
    return {
      ...prev,
      [key]: {
        exitCode: state.exitCode,
        output: prev[key]?.output ?? "",
        state: state.state,
      },
    };
  });
  if (state.state === "exited" && state.exitCode === 0) {
    schedulePassedReset(key);
  }
};

const applyOptimisticState = (
  workspaceId: string,
  scriptName: string,
  state: ScriptState
): void => {
  const key = stateKey(workspaceId, scriptName);
  clearPassedTimer(key);
  setRuntimeStates((prev) => {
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
  for (const timer of passedResetTimers.values()) {
    clearTimeout(timer);
  }
  passedResetTimers.clear();
  flush(() => {
    setScriptsByWorkspace({});
    setRuntimeStates({});
  });
};
