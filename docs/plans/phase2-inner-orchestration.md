# Phase 2 Inner Orchestration Implementation Plan

## Objective

Implement Phase 2 inner orchestration so Missions can decompose into a validated task DAG (`dag` and `max` contract-first modes alongside `seq`), spawn parallel worker workspaces/worktrees, supervise struggling workers via `StruggleWatchdog` + immediate steer, merge worker branches safely via `BranchIntegrator`, and project live DB-backed DAG state into `OrchestratorDag` and `agent:<workerWorkspaceId>` tabs.

## Vertical Slices

### Slice 1 — Schema, Migration 14, `DagGraph`, & `OrchestrationStore`
1. **DB Schema (`packages/server/src/db/schema.ts` & `packages/server/src/db/db.ts`)**:
   - Extend `workspaces` with `kind: "plan" | "mission" | "worker"` (default `"plan"`), `parentWorkspaceId` (nullable FK -> `workspaces.id` ON DELETE CASCADE), `orchestrationTaskId` (nullable text).
   - Add **Migration 14** (`id: 14`) adding the `workspaces` columns + 7 tables:
     - `orchestration_runs`
     - `orchestration_tasks`
     - `orchestration_task_edges` (PK `(from_task_id, to_task_id)`)
     - `orchestration_attempts`
     - `orchestration_artifacts`
     - `orchestration_messages`
     - `orchestration_mutation_receipts` (PK `(scope_id, request_id)`)
   - Update `HistoryStore` (`packages/server/src/history/history-store.ts`) and `protocol.ts` (`WorkspaceRowDto` / `WorkspaceKind`) cleanly without breaking existing `"plan" | "mission"` callers.
2. **Pure `DagGraph` (`packages/server/src/orchestration/dag-graph.ts`)**:
   - Validate `TaskSpecInput[]` and `TaskEdgeInput[]`: reject duplicate keys, unknown `fromKey`/`toKey`, self-loops, cycles (Kahn's/DFS topological sort with readable cycle trace), and `maxDepth`/`maxFanOut` bounds.
   - Compute topological waves and initial `ready` root keys (`in-degree === 0`).
3. **`OrchestrationStore` (`packages/server/src/orchestration/orchestration-store.ts`)**:
   - SQLite-backed transactional store for runs, tasks, edges, attempts, artifacts, messages, and idempotent `orchestration_mutation_receipts`.
   - `promoteReadyTasks` (`O(out_degree)` check when an upstream task completes), attempt failure/circuit-breaker (`maxRetries`, `circuit_broken`), and `buildOrchestrationSnapshot` projection.

### Slice 2 — Role-Scoped MCP Tools, `DagScheduler`, & `BranchIntegrator`
- `transition_mission({ to: "build", tasks?, edges? })` DAG validation + persistence.
- Worker tools (`message_leader`, `complete_task`) and Leader tools (`message_worker`, `manage_task`) in `packages/server/src/mcp/tools.ts` & `mcp-server.ts`.
- Effect-supervised `DagScheduler` (`maxConcurrent = 4`, child worktree allocation, restart recovery) and `BranchIntegrator` (per-Mission `Semaphore(1)` merge, `git diff` artifacts, 3-strike circuit breaker, cascade cancel).

### Slice 3 — `StruggleWatchdog` & Immediate Steer
- Live ACP counters in `ChatHub` (`consecutiveCommandFailures >= 3`, `sameFileEditStreak >= 5`, `inactivityMs >= 90_000`, `outOfScopeEdits >= 2`), cooldowns, watchdog wake packets, and `message_worker(..., mode: "steer")`.

### Slice 4 — `max` Contract-First Mode & Live UI Binding
- Step 0 `contract` commit + `Specify · Wire` node, enable `dag` and `max` in `BuildModeSplitButton`, broadcast `mission.orchestration.updated`, and wire `agent:<workerWorkspaceId>` tabs in `apps/desktop`.

## Verification Commands (Slice 1)
- `pnpm build`
- `pnpm typecheck`
- `pnpm vp test packages/server/src/orchestration/__tests__/dag-graph.test.ts packages/server/src/orchestration/__tests__/orchestration-store.test.ts packages/server/src/__tests__/plan-mcp-missions.e2e.test.ts`
