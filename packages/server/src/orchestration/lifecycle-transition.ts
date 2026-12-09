/**
 * Guarded lifecycle transitions for the Mission DAG.
 *
 * Every task and attempt status change goes through here, so a stale scheduler
 * fiber can never resurrect a settled row: the expected statuses are
 * re-validated inside the `UPDATE ... WHERE status IN (...)` and a write that
 * touched anything other than exactly one row raises `LifecycleConflictError`
 * instead of silently rewriting history.
 *
 * Callers own the transaction (`beginLifecycleWriteTransaction`) so a
 * transition and the projections/effects around it commit atomically together.
 */

import { randomUUID } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";

/** Thrown when a transition is illegal for the graph or lost a concurrent race. */
export class LifecycleConflictError extends Error {
  readonly code = "lifecycle_conflict";

  constructor(message: string) {
    super(message);
    this.name = "LifecycleConflictError";
  }
}

type LifecycleEntity = "attempt" | "task";

interface EntitySpec {
  readonly table: string;
  readonly id: string;
  readonly state: string;
}

const ENTITIES: Record<LifecycleEntity, EntitySpec> = {
  attempt: { id: "id", state: "status", table: "orchestration_attempts" },
  task: { id: "id", state: "status", table: "orchestration_tasks" },
};

/** Explicit legal-edge graph; terminal states have no outgoing edges. */
export const LEGAL_TASK_TRANSITIONS: Record<string, readonly string[]> = {
  cancelled: ["cancelled"],
  completed: ["completed"],
  failed: ["failed", "ready"],
  integrating: ["integrating", "completed", "failed", "cancelled"],
  // `ready` is the retry edge: a dead worker hands its task back for another
  // attempt. Reopening never leaves `completed`/`integrating`/`cancelled`.
  parked: ["parked", "ready", "running", "failed", "cancelled"],
  pending: ["pending", "ready", "cancelled"],
  ready: ["ready", "running", "cancelled"],
  running: [
    "running",
    "ready",
    "parked",
    "integrating",
    "completed",
    "failed",
    "cancelled",
  ],
};

/** Attempts mirror tasks but settle into `circuit_broken` instead of reopening. */
export const LEGAL_ATTEMPT_TRANSITIONS: Record<string, readonly string[]> = {
  cancelled: ["cancelled"],
  circuit_broken: ["circuit_broken"],
  completed: ["completed"],
  failed: ["failed"],
  interrupted: [
    "interrupted",
    "starting",
    "running",
    "parked",
    "failed",
    "circuit_broken",
    "cancelled",
  ],
  // An attempt that exhausts `maxRetries` trips the breaker from wherever it
  // was still live, including a park or a preparation that never dispatched.
  parked: [
    "parked",
    "running",
    "failed",
    "circuit_broken",
    "cancelled",
    "interrupted",
  ],
  running: [
    "running",
    "parked",
    "completed",
    "failed",
    "circuit_broken",
    "cancelled",
    "interrupted",
  ],
  starting: [
    "starting",
    "running",
    "completed",
    "failed",
    "circuit_broken",
    "cancelled",
    "interrupted",
  ],
};

const LEGAL_TRANSITIONS: Record<
  LifecycleEntity,
  Record<string, readonly string[]>
> = {
  attempt: LEGAL_ATTEMPT_TRANSITIONS,
  task: LEGAL_TASK_TRANSITIONS,
};

export interface LifecycleTransaction {
  /** Savepoint released on commit; `null` when this call opened the transaction. */
  readonly savepoint: string | null;
}

/**
 * Opens a write transaction, or a savepoint when one is already open on the
 * shared connection (the scheduler nests transitions inside larger units of
 * work). `BEGIN IMMEDIATE` makes the write lock explicit rather than deferred.
 */
export const beginLifecycleWriteTransaction = (
  sqlite: DatabaseSync,
  savepoint: string,
  mode: "read" | "write" = "write"
): LifecycleTransaction => {
  if (!/^[a-z][a-z0-9_]*$/u.test(savepoint)) {
    throw new Error(`Invalid lifecycle savepoint: ${savepoint}`);
  }
  const nested = sqlite.isTransaction;
  if (nested) {
    sqlite.exec(`SAVEPOINT ${savepoint}`);
  } else if (mode === "read") {
    sqlite.exec("BEGIN");
  } else {
    sqlite.exec("BEGIN IMMEDIATE");
  }
  return { savepoint: nested ? savepoint : null };
};

export const commitLifecycleWriteTransaction = (
  sqlite: DatabaseSync,
  transaction: LifecycleTransaction
): void => {
  sqlite.exec(
    transaction.savepoint ? `RELEASE ${transaction.savepoint}` : "COMMIT"
  );
};

export const rollbackLifecycleWriteTransaction = (
  sqlite: DatabaseSync,
  transaction: LifecycleTransaction
): void => {
  // SQLite ends the whole transaction itself on I/O and disk-full errors;
  // rolling back again would replace that error.
  if (!sqlite.isTransaction) {
    return;
  }
  if (transaction.savepoint) {
    sqlite.exec(`ROLLBACK TO ${transaction.savepoint}`);
    sqlite.exec(`RELEASE ${transaction.savepoint}`);
    return;
  }
  sqlite.exec("ROLLBACK");
};

export interface TransitionInput {
  readonly id: string;
  /** Expected current status(es); re-validated inside the UPDATE's WHERE clause. */
  readonly from: string | readonly string[];
  readonly to: string;
  /** Extra snake_case columns written with the state change. */
  readonly projection?: Record<string, string | number | null>;
}

/** Projection values are bound parameters, while column names are interpolated. */
const PROJECTION_COLUMN = /^[a-z][a-z0-9_]*$/u;

const transition = (
  sqlite: DatabaseSync,
  entity: LifecycleEntity,
  input: TransitionInput
): { changed: boolean } => {
  const spec = ENTITIES[entity];
  const allowed = typeof input.from === "string" ? [input.from] : input.from;
  const current = sqlite
    .prepare(
      `SELECT ${spec.state} AS state FROM ${spec.table} WHERE ${spec.id} = ?`
    )
    .get(input.id) as { state: string } | undefined;
  if (current === undefined) {
    throw new LifecycleConflictError(`${entity} ${input.id} was not found.`);
  }
  if (!allowed.includes(current.state)) {
    throw new LifecycleConflictError(
      `${entity} ${input.id} is ${current.state}; expected ${allowed.join(" or ")}.`
    );
  }
  const legal = LEGAL_TRANSITIONS[entity][current.state] ?? [];
  if (!legal.includes(input.to)) {
    throw new LifecycleConflictError(
      `${entity} ${input.id} cannot transition from ${current.state} to ${input.to}.`
    );
  }
  const projection = Object.entries(input.projection ?? {});
  for (const [column] of projection) {
    if (!PROJECTION_COLUMN.test(column)) {
      throw new Error(`Unsupported lifecycle projection column: ${column}`);
    }
  }
  const assignments = [
    `${spec.state} = ?`,
    ...projection.map(([column]) => `${column} = ?`),
  ];
  const values: (string | number | null)[] = [
    input.to,
    ...projection.map(([, value]) => value),
    input.id,
    ...allowed,
  ];
  const result = sqlite
    .prepare(
      `UPDATE ${spec.table} SET ${assignments.join(", ")}
       WHERE ${spec.id} = ? AND ${spec.state} IN (${allowed.map(() => "?").join(", ")})`
    )
    .run(...values);
  if (Number(result.changes) !== 1) {
    throw new LifecycleConflictError(
      `${entity} ${input.id} changed while transitioning.`
    );
  }
  return { changed: true };
};

export const transitionTask = (
  sqlite: DatabaseSync,
  input: TransitionInput
): { changed: boolean } => transition(sqlite, "task", input);

export const transitionAttempt = (
  sqlite: DatabaseSync,
  input: TransitionInput
): { changed: boolean } => transition(sqlite, "attempt", input);

/** Fresh per-boot epoch id, stamped on attempts and compared at startup recovery. */
export const newRuntimeEpoch = (): string => randomUUID();
