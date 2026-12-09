import { describe, expect, it } from "vite-plus/test";

import { WORKTREE_SETUP_TIMEOUT_MS } from "../../worktree/worktree-setup.ts";
import {
  CODEDB_SEED_ALLOWANCE_MS,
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
  }
): OrchestrationAttemptRow => ({
  attemptNumber: 1,
  branch: `sakti/${overrides.id}`,
  endedAt: null,
  failedStage: null,
  heartbeatAt: null,
  integrationStartedAt: null,
  liveness: "live",
  lastError: null,
  lastRevivedAt: null,
  revivalCount: 0,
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
  live: readonly OrchestrationAttemptRow[]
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

    expect(outcome.reaped.map((reaped) => reaped.attemptId)).toEqual(["a1"]);
    expect(failures).toHaveLength(1);
    expect(failures[0]?.attemptId).toBe("a1");
    expect(failures[0]?.failedStage).toBe("execution");
    expect(failures[0]?.lastError).toMatch(
      /^reaped: no worker activity for \d+s$/u
    );
  });

  it("never reaps an interrupted attempt even when its heartbeat is stale", () => {
    const interrupted = attempt({
      heartbeatAt: isoAgo(RUNNING_ATTEMPT_DEADLINE_MS * 2),
      id: "interrupted",
      startedAt: isoAgo(RUNNING_ATTEMPT_DEADLINE_MS * 3),
      status: "interrupted",
    });
    const { store, failures } = fakeStore([interrupted]);

    expect(reapStaleAttempts(store, () => NOW).reaped).toEqual([]);
    expect(failures).toEqual([]);
  });

  it("leaves a fresh starting attempt alone", () => {
    const fresh = attempt({
      id: "a2",
      startedAt: isoAgo(1_000),
      status: "starting",
    });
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
    const { store, failures } = fakeStore([
      staleUpdate,
      freshUpdate,
      freshHeartbeat,
    ]);

    const outcome = reapStaleAttempts(store, () => NOW);

    expect(outcome.reaped.map((reaped) => reaped.attemptId)).toEqual(["a4"]);
    expect(failures.map((call) => call.attemptId)).toEqual(["a4"]);
    expect(failures[0]?.lastError).toContain(
      `${Math.round((RUNNING_ATTEMPT_DEADLINE_MS + 1_000) / 1000)}s`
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

    expect(outcome.reaped.map((reaped) => reaped.attemptId)).toEqual([
      "a7",
      "a8",
    ]);
    expect(failures).toHaveLength(2);
  });
});

describe("reapStaleAttempts during the launch window", () => {
  it("budgets the codedb seed on top of the setup timeout", () => {
    // A cold codedb seed is a legitimate multi-minute step inside `starting`,
    // so the deadline must be the sum of the steps, not one of them.
    expect(STARTING_ATTEMPT_DEADLINE_MS).toBe(
      WORKTREE_SETUP_TIMEOUT_MS + CODEDB_SEED_ALLOWANCE_MS + 120_000
    );
  });

  it("leaves an attempt alone while it is still inside the codedb allowance", () => {
    const seeding = attempt({
      id: "seeding",
      startedAt: isoAgo(
        WORKTREE_SETUP_TIMEOUT_MS + CODEDB_SEED_ALLOWANCE_MS + 60_000
      ),
      status: "starting",
    });
    const { store, failures } = fakeStore([seeding]);

    expect(reapStaleAttempts(store, () => NOW).reaped).toEqual([]);
    expect(failures).toEqual([]);
  });
});

describe("reapStaleAttempts outcome", () => {
  it("reports the facts a consequence step needs", () => {
    const stale = attempt({
      attemptNumber: 3,
      id: "a1",
      startedAt: isoAgo(RUNNING_ATTEMPT_DEADLINE_MS + 5000),
      status: "running",
    });
    const failures: string[] = [];
    const store: ReapableStore = {
      listLiveAttempts: () => [stale],
      recordAttemptFailure: (input) => {
        failures.push(input.attemptId);
        return { alreadySettled: false, circuitBroken: true };
      },
    };

    const [reaped] = reapStaleAttempts(store, () => NOW).reaped;

    expect(reaped).toMatchObject({
      alreadySettled: false,
      attemptId: "a1",
      attemptNumber: 3,
      circuitBroken: true,
      taskId: "task-a1",
      workerWorkspaceId: "ws-a1",
    });
    expect(reaped?.idleMs).toBeGreaterThanOrEqual(RUNNING_ATTEMPT_DEADLINE_MS);
    expect(failures).toEqual(["a1"]);
  });

  it("flags a settlement another path already won", () => {
    const stale = attempt({
      id: "a1",
      startedAt: isoAgo(RUNNING_ATTEMPT_DEADLINE_MS + 5000),
      status: "running",
    });
    const store: ReapableStore = {
      listLiveAttempts: () => [stale],
      recordAttemptFailure: () => ({
        alreadySettled: true,
        circuitBroken: false,
      }),
    };

    expect(reapStaleAttempts(store, () => NOW).reaped[0]?.alreadySettled).toBe(
      true
    );
  });

  it("keeps reaping after one attempt's settlement throws", () => {
    const broken = attempt({
      id: "broken",
      startedAt: isoAgo(RUNNING_ATTEMPT_DEADLINE_MS + 5000),
      status: "running",
    });
    const healthy = attempt({
      id: "healthy",
      startedAt: isoAgo(RUNNING_ATTEMPT_DEADLINE_MS + 5000),
      status: "running",
    });
    const store: ReapableStore = {
      listLiveAttempts: () => [broken, healthy],
      recordAttemptFailure: (input) => {
        if (input.attemptId === "broken") {
          throw new Error("database is locked");
        }
        return { alreadySettled: false, circuitBroken: false };
      },
    };

    // One bad settlement must not stop the pass: the next tick retries it, and
    // the other stale worker has to be reaped now.
    expect(
      reapStaleAttempts(store, () => NOW).reaped.map(
        (reaped) => reaped.attemptId
      )
    ).toEqual(["healthy"]);
  });
});
