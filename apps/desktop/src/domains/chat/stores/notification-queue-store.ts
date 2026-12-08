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
  turnId: string;
}

const [permissionQueue, setPermissionQueue] = createSignal<QueuedPermission[]>(
  []
);
const [interruptedMissions, setInterruptedMissions] = createSignal<
  InterruptedMission[]
>([]);
const [resumeToastDismissed, setResumeToastDismissed] = createSignal(false);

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
  flush(() => {
    setPermissionQueue([]);
    setInterruptedMissions([]);
    setResumeToastDismissed(false);
  });
};

export {
  clearInterrupted,
  dismissResumeToast,
  enqueuePermission,
  interruptedMissions,
  permissionQueue,
  removePermission,
  resetNotificationQueues,
  resumeToastDismissed,
  setInterrupted,
};
