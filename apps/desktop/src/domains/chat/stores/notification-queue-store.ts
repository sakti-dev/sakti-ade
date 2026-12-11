import { createSignal, flush } from "solid-js";

export interface QueuedPermission {
  id: string;
  workspaceId: string;
  missionName: string;
  toolCallId: string;
  title: string;
  approveOptionId: string;
  approveAlwaysOptionId?: string;
  denyOptionId: string;
  /** `_meta["agy.security.warning"]` rendered above the actions. */
  warning?: string;
  /** Inline `elicitation` / `interaction_` questionnaire. */
  question?: PermissionQuestion;
}

/** One field of an inline `ask_question` form. */
export interface PermissionQuestionField {
  name: string;
  label: string;
  type: "text" | "choice" | "multi_select";
  options?: readonly { value: string; label: string }[];
  placeholder?: string;
}

export interface PermissionQuestion {
  message: string;
  fields: readonly PermissionQuestionField[];
}

export interface InterruptedMission {
  workspaceId: string;
  turnId: string | null;
}

export interface ScriptToast {
  readonly id: string;
  readonly workspaceId: string;
  readonly scriptName: string;
  readonly exitCode: number;
  readonly durationMs?: number;
}

const [permissionQueue, setPermissionQueue] = createSignal<QueuedPermission[]>(
  []
);
const [interruptedMissions, setInterruptedMissions] = createSignal<
  InterruptedMission[]
>([]);
const [resumeToastDismissed, setResumeToastDismissed] = createSignal(false);
const [scriptToasts, setScriptToasts] = createSignal<ScriptToast[]>([]);
const scriptToastTimers = new Map<string, ReturnType<typeof setTimeout>>();

const SCRIPT_PASS_AUTO_DISMISS_MS = 4000;

const dismissScriptToast = (id: string): void => {
  const timer = scriptToastTimers.get(id);
  if (timer !== undefined) {
    clearTimeout(timer);
    scriptToastTimers.delete(id);
  }
  flush(() => {
    setScriptToasts((prev) => prev.filter((item) => item.id !== id));
  });
};

const enqueueScriptToast = (input: Omit<ScriptToast, "id">): void => {
  const id = `${input.workspaceId}\u0000${input.scriptName}`;
  const existingTimer = scriptToastTimers.get(id);
  if (existingTimer !== undefined) {
    clearTimeout(existingTimer);
    scriptToastTimers.delete(id);
  }
  flush(() => {
    setScriptToasts((prev) => [
      ...prev.filter((item) => item.id !== id),
      { ...input, id },
    ]);
  });
  if (input.exitCode === 0) {
    const timer = setTimeout(() => {
      dismissScriptToast(id);
    }, SCRIPT_PASS_AUTO_DISMISS_MS);
    scriptToastTimers.set(id, timer);
  }
};

const enqueuePermission = (item: QueuedPermission): void => {
  flush(() => {
    setPermissionQueue((prev) => {
      if (prev.some((p) => p.id === item.id)) {
        return prev;
      }
      return [...prev, item];
    });
  });
};

const removePermission = (permissionId: string): void => {
  flush(() => {
    setPermissionQueue((prev) => prev.filter((p) => p.id !== permissionId));
  });
};

const setInterrupted = (missions: InterruptedMission[]): void => {
  flush(() => {
    setInterruptedMissions(missions);
    setResumeToastDismissed(false);
  });
};

const dismissResumeToast = (): void => {
  flush(() => {
    setResumeToastDismissed(true);
  });
};

const clearInterrupted = (): void => {
  flush(() => {
    setInterruptedMissions([]);
  });
};

const resetNotificationQueues = (): void => {
  for (const timer of scriptToastTimers.values()) {
    clearTimeout(timer);
  }
  scriptToastTimers.clear();
  flush(() => {
    setPermissionQueue([]);
    setInterruptedMissions([]);
    setResumeToastDismissed(false);
    setScriptToasts([]);
  });
};

export {
  clearInterrupted,
  dismissResumeToast,
  dismissScriptToast,
  enqueuePermission,
  enqueueScriptToast,
  interruptedMissions,
  permissionQueue,
  removePermission,
  resetNotificationQueues,
  resumeToastDismissed,
  scriptToasts,
  setInterrupted,
};
