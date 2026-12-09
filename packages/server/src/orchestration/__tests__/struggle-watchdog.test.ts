import { describe, expect, it } from "vite-plus/test";

import { DEFAULT_WATCHDOG_THRESHOLDS, StruggleWatchdog } from "../struggle-watchdog.ts";
import type { WatchdogAlert, WatchdogThresholds } from "../struggle-watchdog.ts";

const ATTEMPT_ID = "attempt-1";
const TASK_ID = "task-auth";
const WORKSPACE_ID = "worker-ws-1";

interface TestWatchdog {
  readonly watchdog: StruggleWatchdog;
  readonly advance: (ms: number) => void;
}

const makeWatchdog = (thresholds: Partial<WatchdogThresholds> = {}): TestWatchdog => {
  let clock = 1_000_000;
  const watchdog = new StruggleWatchdog({ now: () => clock, thresholds });
  return {
    advance: (ms: number): void => {
      clock += ms;
    },
    watchdog,
  };
};

const register = (
  watchdog: StruggleWatchdog,
  ownedPaths: readonly string[] = [],
  attemptId: string = ATTEMPT_ID,
): void => {
  watchdog.registerAttempt({
    attemptId,
    ownedPaths,
    taskId: TASK_ID,
    workerWorkspaceId: WORKSPACE_ID,
  });
};

const failCommand = (
  watchdog: StruggleWatchdog,
  errorText = "tsc failed",
  attemptId: string = ATTEMPT_ID,
): WatchdogAlert | null =>
  watchdog.recordToolEvent(attemptId, {
    errorText,
    status: "failed",
    toolKind: "execute",
    toolName: "bash",
  });

const passCommand = (watchdog: StruggleWatchdog, attemptId = ATTEMPT_ID): WatchdogAlert | null =>
  watchdog.recordToolEvent(attemptId, {
    status: "completed",
    toolKind: "execute",
    toolName: "bash",
  });

const editFile = (
  watchdog: StruggleWatchdog,
  filePath: string,
  attemptId: string = ATTEMPT_ID,
): WatchdogAlert | null =>
  watchdog.recordToolEvent(attemptId, {
    filePaths: [filePath],
    status: "completed",
    toolKind: "edit",
    toolName: "edit",
  });

const editFileTimes = (
  watchdog: StruggleWatchdog,
  filePath: string,
  times: number,
): readonly (WatchdogAlert | null)[] => {
  const alerts: (WatchdogAlert | null)[] = [];
  for (let index = 0; index < times; index += 1) {
    alerts.push(editFile(watchdog, filePath));
  }
  return alerts;
};

describe("StruggleWatchdog defaults", () => {
  it("ships the documented thresholds", () => {
    expect(DEFAULT_WATCHDOG_THRESHOLDS).toStrictEqual({
      cooldownMs: 90_000,
      consecutiveCommandFailures: 3,
      inactivityMs: 90_000,
      longRunningToolMs: 600_000,
      outOfScopeEdits: 2,
      sameFileEditStreak: 5,
    });
  });
});

describe("StruggleWatchdog consecutive_command_failures", () => {
  it("fires on the third consecutive failing command", () => {
    const { watchdog } = makeWatchdog();
    register(watchdog);

    expect(failCommand(watchdog)).toBeNull();
    expect(failCommand(watchdog)).toBeNull();

    const alert = failCommand(watchdog);
    expect(alert?.reason).toBe("consecutive_command_failures");
    expect(alert).toMatchObject({
      attemptId: ATTEMPT_ID,
      taskId: TASK_ID,
      workerWorkspaceId: WORKSPACE_ID,
    });
    expect(alert?.recentErrors).toStrictEqual(["tsc failed"]);
    expect(alert?.snapshotAlert).toContain("cmd_failures=3");
    expect(alert?.summary).toContain("3 failing command calls");
  });

  it("resets the streak after a passing command", () => {
    const { watchdog } = makeWatchdog();
    register(watchdog);

    expect(failCommand(watchdog)).toBeNull();
    expect(failCommand(watchdog)).toBeNull();
    expect(passCommand(watchdog)).toBeNull();
    expect(failCommand(watchdog)).toBeNull();
    expect(failCommand(watchdog)).toBeNull();
    expect(failCommand(watchdog)?.reason).toBe("consecutive_command_failures");
  });

  it("ignores events for an unregistered attempt", () => {
    const { watchdog } = makeWatchdog();

    expect(failCommand(watchdog, "boom", "attempt-unknown")).toBeNull();
  });
});

describe("StruggleWatchdog same_file_edit_streak", () => {
  it("fires on the fifth edit of the same file", () => {
    const { watchdog } = makeWatchdog();
    register(watchdog);

    const alerts = editFileTimes(watchdog, "packages/server/src/hub/chat-hub.ts", 5);

    expect(alerts.slice(0, 4)).toStrictEqual([null, null, null, null]);
    expect(alerts[4]?.reason).toBe("same_file_edit_streak");
    expect(alerts[4]?.summary).toContain("packages/server/src/hub/chat-hub.ts 5 times");
    expect(alerts[4]?.snapshotAlert).toContain("edit_streak=5");
  });

  it("restarts the streak when the worker switches files", () => {
    const { watchdog } = makeWatchdog();
    register(watchdog);

    editFileTimes(watchdog, "packages/server/src/a.ts", 4);
    const switched = editFileTimes(watchdog, "packages/server/src/b.ts", 5);

    expect(switched.slice(0, 4)).toStrictEqual([null, null, null, null]);
    expect(switched[4]?.reason).toBe("same_file_edit_streak");
    expect(switched[4]?.summary).toContain("packages/server/src/b.ts");
  });

  it("resets the streak after a passing command", () => {
    const { watchdog, advance } = makeWatchdog();
    register(watchdog);

    expect(editFileTimes(watchdog, "packages/server/src/a.ts", 5)[4]?.reason).toBe(
      "same_file_edit_streak",
    );

    advance(90_000);
    expect(passCommand(watchdog)).toBeNull();

    const afterCheck = editFileTimes(watchdog, "packages/server/src/a.ts", 5);
    expect(afterCheck.slice(0, 4)).toStrictEqual([null, null, null, null]);
    expect(afterCheck[4]?.reason).toBe("same_file_edit_streak");
  });
});

describe("StruggleWatchdog out_of_scope_edits", () => {
  it("fires on the second edit outside the owned paths", () => {
    const { watchdog } = makeWatchdog();
    register(watchdog, ["packages/server/src/hub"]);

    expect(editFile(watchdog, "packages/server/src/hub/chat-hub.ts")).toBeNull();
    // Prefix matching is segment-aware: `hub-extra` is not inside `hub`.
    expect(editFile(watchdog, "packages/server/src/hub-extra/x.ts")).toBeNull();

    const alert = editFile(watchdog, "apps/desktop/src/app.tsx");
    expect(alert?.reason).toBe("out_of_scope_edits");
    expect(alert?.outOfScopePaths).toStrictEqual([
      "packages/server/src/hub-extra/x.ts",
      "apps/desktop/src/app.tsx",
    ]);
    expect(alert?.snapshotAlert).toContain("out_of_scope=2");
  });

  it("ignores every edit when ownedPaths is empty", () => {
    const { watchdog } = makeWatchdog();
    register(watchdog, []);

    const alerts = [
      ...editFileTimes(watchdog, "packages/server/src/hub/chat-hub.ts", 2),
      ...editFileTimes(watchdog, "apps/desktop/src/app.tsx", 2),
    ];

    expect(alerts).toStrictEqual([null, null, null, null]);
  });

  it("matches owned paths after normalizing windows separators", () => {
    const { watchdog } = makeWatchdog();
    register(watchdog, ["packages/server/src/hub"]);

    const alerts = editFileTimes(watchdog, ".\\packages\\server\\src\\hub\\chat-hub.ts", 2);

    expect(alerts).toStrictEqual([null, null]);
  });
});

describe("StruggleWatchdog inactivity", () => {
  it("fires after 90_000ms of silence", () => {
    const { watchdog, advance } = makeWatchdog();
    register(watchdog);

    advance(89_999);
    expect(watchdog.checkInactivity(ATTEMPT_ID)).toBeNull();

    advance(1);
    const alert = watchdog.checkInactivity(ATTEMPT_ID);
    expect(alert?.reason).toBe("inactivity");
    expect(alert?.snapshotAlert).toContain("idle_ms=90000");

    advance(60_000);
    expect(watchdog.checkInactivity(ATTEMPT_ID)).toBeNull();
  });

  it("restarts the clock on output activity", () => {
    const { watchdog, advance } = makeWatchdog();
    register(watchdog);

    advance(80_000);
    watchdog.recordOutputActivity(ATTEMPT_ID);
    advance(80_000);

    expect(watchdog.checkInactivity(ATTEMPT_ID)).toBeNull();

    advance(10_000);
    expect(watchdog.checkInactivity(ATTEMPT_ID)?.reason).toBe("inactivity");
  });

  it("is suppressed while waiting for permission", () => {
    const { watchdog, advance } = makeWatchdog();
    register(watchdog);

    watchdog.setWaitingForPermission(ATTEMPT_ID, true);
    advance(200_000);
    expect(watchdog.checkInactivity(ATTEMPT_ID)).toBeNull();

    watchdog.setWaitingForPermission(ATTEMPT_ID, false);
    advance(89_999);
    expect(watchdog.checkInactivity(ATTEMPT_ID)).toBeNull();

    advance(1);
    expect(watchdog.checkInactivity(ATTEMPT_ID)?.reason).toBe("inactivity");
  });

  it("treats a pending command as activity, not silence", () => {
    const { watchdog, advance } = makeWatchdog();
    register(watchdog);

    // A long build: the shell call goes pending and produces no output.
    expect(
      watchdog.recordToolEvent(ATTEMPT_ID, {
        status: "pending",
        toolCallId: "tool-cargo",
        toolKind: "execute",
        toolName: "bash",
      }),
    ).toBeNull();
    advance(150_000);
    expect(watchdog.checkInactivity(ATTEMPT_ID)).toBeNull();

    // Repeated pending updates for the same tool call do not stack.
    watchdog.recordToolEvent(ATTEMPT_ID, {
      status: "pending",
      toolCallId: "tool-cargo",
      toolKind: "execute",
      toolName: "bash",
    });
    advance(80_000);
    expect(watchdog.checkInactivity(ATTEMPT_ID)).toBeNull();

    // Once the command settles, the ordinary idle clock runs again.
    expect(
      watchdog.recordToolEvent(ATTEMPT_ID, {
        status: "completed",
        toolCallId: "tool-cargo",
        toolKind: "execute",
        toolName: "bash",
      }),
    ).toBeNull();
    advance(89_999);
    expect(watchdog.checkInactivity(ATTEMPT_ID)).toBeNull();
    advance(1);
    expect(watchdog.checkInactivity(ATTEMPT_ID)?.reason).toBe("inactivity");
  });

  it("alerts when a pending command outruns the long-running limit", () => {
    const { watchdog, advance } = makeWatchdog();
    register(watchdog);

    watchdog.recordToolEvent(ATTEMPT_ID, {
      status: "pending",
      toolCallId: "tool-hang",
      toolKind: "execute",
      toolName: "bash",
    });
    advance(DEFAULT_WATCHDOG_THRESHOLDS.longRunningToolMs - 1);
    expect(watchdog.checkInactivity(ATTEMPT_ID)).toBeNull();

    advance(1);
    const alert = watchdog.checkInactivity(ATTEMPT_ID);
    expect(alert?.reason).toBe("inactivity");
    expect(alert?.summary).toContain("running");
  });
});

describe("StruggleWatchdog cooldown and latches", () => {
  it("fires one alert per trigger until the Leader steers", () => {
    const { watchdog } = makeWatchdog();
    register(watchdog);

    expect(failCommand(watchdog)).toBeNull();
    expect(failCommand(watchdog)).toBeNull();
    expect(failCommand(watchdog)?.reason).toBe("consecutive_command_failures");

    watchdog.resetOnSteer(ATTEMPT_ID);

    expect(failCommand(watchdog)).toBeNull();
    expect(failCommand(watchdog)).toBeNull();
    expect(failCommand(watchdog)?.reason).toBe("consecutive_command_failures");
  });

  it("suppresses a different trigger inside the cooldown window", () => {
    const { watchdog, advance } = makeWatchdog();
    register(watchdog);

    expect(failCommand(watchdog)).toBeNull();
    expect(failCommand(watchdog)).toBeNull();
    expect(failCommand(watchdog)?.reason).toBe("consecutive_command_failures");

    const duringCooldown = editFileTimes(watchdog, "packages/server/src/a.ts", 5);
    expect(duringCooldown).toStrictEqual([null, null, null, null, null]);

    advance(90_000);
    expect(editFile(watchdog, "packages/server/src/a.ts")?.reason).toBe("same_file_edit_streak");
  });

  it("stops tracking after clearAttempt", () => {
    const { watchdog, advance } = makeWatchdog();
    register(watchdog);
    watchdog.clearAttempt(ATTEMPT_ID);

    expect(failCommand(watchdog)).toBeNull();
    advance(90_000);
    expect(watchdog.checkInactivity(ATTEMPT_ID)).toBeNull();
  });
});
