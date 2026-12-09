import { describe, expect, it } from "vite-plus/test";
import {
  RUNNING_ATTEMPT_DEADLINE_MS,
  STARTING_ATTEMPT_DEADLINE_MS,
  type ReapableStore,
  reapStaleAttempts,
} from "../attempt-reaper.ts";
import type { OrchestrationAttemptRow } from "../orchestration-store.ts";

const NOW = Date.parse("2026-01-01T12:00:00.000Z");

const isoAgo = (ms: number): string => new Date(NOW - ms).toISOString();

const attempt = (
  overrides: Partial<OrchestrationAttemptRow> & {
    readonly id: string;
    readonly status: OrchestrationAttemptRow["status"];
  },
): OrchestrationAttemptRow => ({
  attemptNumber: 1,
  branch: `sakti/${overrides.id}`,
  endedAt: null,
  failedStage: null,
  heartbeatAt: null,
  liveness: "live",
  lastError: null,
  runtimeEpoch: "epoch-1",
  startedAt: isoAgo(0),
  taskId: `task-${overrides.id}`,
  updatedAt: null,
  workerWorkspaceId: `ws-${overrides.id}`,
  worktreePath: `/tmp/${overrides.id}`,
  worktreeReleased: 0,
  ...overrides,
});

interface FailureCall {
  readonly attemptId: string;
  readonly failedStage: string;
  readonly lastError: string;
}

const fakeStore = (
  live: readonly OrchestrationAttemptRow[],
): { store: ReapableStore; failures: FailureCall[] } => {
  const failures: FailureCall[] = [];
  return {
    failures,
    store: {
      listLiveAttempts: () => [...live],
      recordAttemptFailure: (input) => {
        failures.push(input);
      },
    },
  };
};

describe("reapStaleAttempts", () => {
  it("settles a starting attempt that outlived the setup deadline", () => {
    const stale = attempt({
      id: "a1",
      startedAt: isoAgo(STARTING_ATTEMPT_DEADLINE_MS + 5_000),
      status: "starting",
    });
    const { store, failures } = fakeStore([stale]);

    const outcome = reapStaleAttempts(store, () => NOW);

    expect(outcome.reaped).toEqual(["a1"]);
    expect(failures).toHaveLength(1);
    expect(failures[0]?.attemptId).toBe("a1");
    expect(failures[0]?.failedStage).toBe("execution");
    expect(failures[0]?.lastError).toMatch(/^reaped: no worker activity for \d+s$/u);
  });

  it("leaves a fresh starting attempt alone", () => {
    const fresh = attempt({ id: "a2", startedAt: isoAgo(1_000), status: "starting" });
    const { store, failures } = fakeStore([fresh]);

    expect(reapStaleAttempts(store, () => NOW).reaped).toEqual([]);
    expect(failures).toEqual([]);
  });

  it("leaves a running attempt inside the activity window alone", () => {
    const busy = attempt({
      heartbeatAt: isoAgo(RUNNING_ATTEMPT_DEADLINE_MS - 60_000),
      id: "a3",
      startedAt: isoAgo(RUNNING_ATTEMPT_DEADLINE_MS * 3),
      status: "running",
    });
    const { store, failures } = fakeStore([busy]);

    expect(reapStaleAttempts(store, () => NOW).reaped).toEqual([]);
    expect(failures).toEqual([]);
  });

  it("prefers the newest of heartbeat, update and start when measuring silence", () => {
    const staleUpdate = attempt({
      id: "a4",
      startedAt: isoAgo(RUNNING_ATTEMPT_DEADLINE_MS * 5),
      status: "running",
      updatedAt: isoAgo(RUNNING_ATTEMPT_DEADLINE_MS + 1_000),
    });
    const freshUpdate = attempt({
      id: "a5",
      startedAt: isoAgo(RUNNING_ATTEMPT_DEADLINE_MS * 5),
      status: "running",
      updatedAt: isoAgo(1_000),
    });
    const freshHeartbeat = attempt({
      heartbeatAt: isoAgo(1_000),
      id: "a6",
      startedAt: isoAgo(RUNNING_ATTEMPT_DEADLINE_MS * 5),
      status: "running",
      updatedAt: isoAgo(RUNNING_ATTEMPT_DEADLINE_MS * 2),
    });
    const { store, failures } = fakeStore([staleUpdate, freshUpdate, freshHeartbeat]);

    const outcome = reapStaleAttempts(store, () => NOW);

    expect(outcome.reaped).toEqual(["a4"]);
    expect(failures.map((call) => call.attemptId)).toEqual(["a4"]);
    expect(failures[0]?.lastError).toContain(
      `${Math.round((RUNNING_ATTEMPT_DEADLINE_MS + 1_000) / 1000)}s`,
    );
  });

  it("reaps every stale attempt in one pass and ignores settled rows", () => {
    const live = [
      attempt({ id: "a6", startedAt: isoAgo(0), status: "starting" }),
      attempt({
        id: "a7",
        startedAt: isoAgo(STARTING_ATTEMPT_DEADLINE_MS + 1),
        status: "starting",
      }),
      attempt({
        id: "a8",
        startedAt: isoAgo(RUNNING_ATTEMPT_DEADLINE_MS + 1),
        status: "running",
      }),
      // A settled attempt is not live, so the store would not list it; if one
      // leaks through, it must not be handed to `recordAttemptFailure` again.
      attempt({
        heartbeatAt: isoAgo(RUNNING_ATTEMPT_DEADLINE_MS + 1),
        id: "a9",
        startedAt: isoAgo(RUNNING_ATTEMPT_DEADLINE_MS * 2),
        status: "completed",
      }),
    ];
    const { store, failures } = fakeStore(live);

    const outcome = reapStaleAttempts(store, () => NOW);

    expect(outcome.reaped).toEqual(["a7", "a8"]);
    expect(failures).toHaveLength(2);
  });
});
