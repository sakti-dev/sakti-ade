# Contract Freeze & Worker Todos Spec

**Status:** ready-for-agent

## Problem Statement

When a user approves a **Mission** with **Max Parallel · Contract-First**, the UI promises parallel **Work Slice** workers after a contract freeze, yet the system currently skips any contract-freeze phase and immediately spawns parallel **Workers** from the pre-build **Mission** branch. Because `Specify` is intentionally doc-only (the user has not approved the plan or chosen the build mode yet), shared interfaces, schemas, DTOs, and stubs across domains do not exist on disk when parallel **Workers** cut their worktrees.

In addition, **Specify** is never instructed to decompose work into **Work Slices** (`tasks` and `edges`), and **Workers** receive a sparse prompt that omits the **Mission** spec files, frozen contract pointers, verification reminders, and any Claude Code / OpenCode-style **Todos** checklist for step-by-step guidance and live progress tracking.

## Solution

1. **Leader Contract Freeze in Max Parallel**:
   - When the user clicks **Approve to Build → Max Parallel · Contract-First**, the **Leader** enters a **Contract Freeze** turn on the **Mission** branch before any **Worker** worktrees are allocated.
   - The **Leader** writes the scattered shared contracts across domains (DB schemas, protocol DTOs, service interfaces, client types/stubs), verifies typecheck passes, and calls `launch_workers` (`{ contractSummary, contractFiles?, tasks?, edges? }`).
   - `launch_workers` auto-commits any clean working-tree changes on the **Mission** branch if the **Leader** did not already commit, starts the `max` DAG run anchored at that frozen contract commit, and appends the trailing `wire-integrate` slice.
   - `Parallel · Wait for Unblocked` (`dag`) continues to launch `Specify`'s DAG immediately without a **Contract Freeze** turn.
2. **Pre-Seeded & Live-Tracked Worker Todos**:
   - `TaskSpec` gains an optional ordered `todos` array (`string[]`) authored by `Specify` or refined by the **Leader** in `launch_workers`.
   - `Todos` are persisted per **Work Slice** in SQLite, injected into the **Worker**'s initial prompt, and updated live by the **Worker** via a `update_todos` MCP tool (`pending` | `in_progress` | `completed`).
   - Progress broadcasts via `mission.orchestration.updated` and renders on the **Work Slice** card in the desktop Orchestrator.
   - `complete_task` does not block if some **Todos** remain unchecked.
3. **Grounded Specify & Worker Prompts**:
   - `Specify` learns how to propose **Work Slices** (`tasks`, `edges`, `ownedPaths`, `todos`) on `transition_mission({ to: "build" })`.
   - `buildWorkerPrompt` injects the **Mission** spec file paths, `contractSummary` + `contractFiles` (when present), ordered **Todos** + `update_todos` usage, and a verification reminder before `complete_task`.

## User Stories

1. As a user, I want `Specify` to stay doc-only until I approve the build, so that unapproved or revised plans never pollute my **Mission** branch with code edits.
2. As a user, I want **Specify** to decompose multi-domain features into **Work Slices** with `ownedPaths` and ordered **Todos**, so that **Parallel · DAG** and **Max Parallel** have actionable parallel slices ready at **Approve to Build**.
3. As a user, I want selecting **Max Parallel · Contract-First** to run a **Leader** **Contract Freeze** turn first, so that shared interfaces, schemas, and DTOs across multiple domains are written and typechecked before parallel **Workers** start.
4. As a **Leader**, I want to call `launch_workers` with `contractSummary`, `contractFiles`, and optional refined `tasks`/`edges` once contracts pass typecheck, so that I can tailor slice briefs and `ownedPaths` to the exact files I froze.
5. As a **Leader**, I want `launch_workers` to auto-commit any uncommitted contract files on the **Mission** branch if I forgot to run `git commit`, so that **Worker** worktrees never miss the frozen contracts or fail on a superfluous round-trip.
6. As a **Leader**, if my **Contract Freeze** turn ends without calling `launch_workers` (and without asking the user a question), I want the server to nudge me to either call `launch_workers` or report what is blocking, so that the **Mission** never stalls silently in limbo.
7. As a **Worker**, I want my worktree to be cut from the **Mission** branch *after* the **Contract Freeze** commit lands, so that all shared types and stubs exist on disk and `tsc` catches shape mismatches immediately.
8. As a **Worker**, I want my initial prompt to list the **Mission** spec files, the frozen `contractSummary` and `contractFiles`, my **Work Slice** `ownedPaths`, my ordered **Todos**, and a reminder to run checks before `complete_task`, so that I have full context despite starting with zero prior conversation history.
9. As a **Worker**, I want an `update_todos` MCP tool to mark my **Todos** as `pending`, `in_progress`, or `completed` (and adjust sub-steps if needed), so that I have structured step-by-step guidance across every **Harness**.
10. As a **Worker**, I want `complete_task` to succeed even if I forgot to check off a **Todo**, so that I never get trapped in a retry loop after finishing my work.
11. As a user, I want to see each **Work Slice**'s live **Todos** progress inside the desktop Orchestrator view, so that I can tell at a glance what step each parallel **Worker** is on.
12. As a user, I want **Parallel · Wait for Unblocked** (`dag`) to keep skipping **Contract Freeze** and start `Specify`'s DAG immediately on approval, so that explicit dependency chains (`db -> api -> ui`) launch without an extra **Leader** turn.
13. As a user, I want **1 Worker · Sequential** (`seq`) to keep ignoring `tasks`/`edges` and running a single sequential worker, so that small or linear **Missions** stay simple.

## Implementation Decisions

- **Terminology (Glossary)**: Canonicalized **Leader**, **Worker**, **Work Slice** (the parallel worktree DAG unit, avoiding `Todo` for parallel units), **Todos** (ordered per-slice step checklist), and **Contract Freeze**.
- **Database Schema**:
  - Persist `todos_json` on `orchestration_tasks` (default `[]`) to store `{ content, status }[]`.
  - Persist `contract_summary` and `contract_files_json` on `orchestration_runs` (nullable) so **Contract Freeze** context survives server restarts and task retries.
  - Persist pending max-build approval payload (or equivalent durable state) while awaiting the **Leader**'s `launch_workers` call so a server restart during **Contract Freeze** does not lose the planned **Work Slices**.
- **Protocol & Snapshot DTOs**:
  - Add `TaskTodoItemDto` (`{ content: string; status: "pending" | "in_progress" | "completed" }`) and optional `todos?: readonly TaskTodoItemDto[]` on `OrchestratorNodeDto`.
- **MCP Toolkits & Exposure**:
  - Extend `TaskSpec` with `todos?: string[]`.
  - Add `launch_workers({ contractSummary, contractFiles?, tasks?, edges? })` to the Mission toolkit, gated to **Mission** workspaces in `build` phase awaiting **Max Parallel** worker launch (no active orchestration run yet).
  - Add `update_todos({ todos })` to the Worker toolkit, broadcasting `mission.orchestration.updated` on every update.
  - Mirror schema and handlers in both the Effect `McpServer.layerHttp` toolkits and the stateless JSON-RPC fallback, keeping context budget tests green.
- **Git & Scheduler Behavior**:
  - Add a branch-integrator helper to stage and commit dirty contract changes on the **Mission** branch inside `launch_workers` (rejecting only if the worktree has merge conflicts or is not a valid git repository).
  - `startDagRun` records `contractSummary` and `contractFiles`, captures `HEAD` of the **Mission** branch as `baseCommitSha`, and runs `augmentMaxGraph` to append `wire-integrate` when there are two or more leaf **Work Slices**.
  - Enrich `buildWorkerPrompt` with **Mission** spec file paths, **Contract Freeze** context, **Todos** + `update_todos` instructions, and pre-completion check reminders.
- **ChatHub Orchestration**:
  - `approveDagBuild` with `mode: "dag"` starts `startDagRun` immediately.
  - `approveDagBuild` with `mode: "max"` transitions the **Mission** to `build`, stores the pending max-build DAG, and starts the **Leader** **Contract Freeze** turn using `buildContractFreezePrompt`.

## Testing Decisions

- **Only test external behavior** (SQLite persistence, git branch/worktree state, MCP tool responses, WebSocket broadcasts, and rendered Solid UI) rather than internal helper structure.
- **Modules & Seams**:
  1. `DagScheduler` + `BranchIntegrator` sandbox (`dag-scheduler.e2e.test.ts`, `branch-integrator.test.ts`, `orchestration-store.test.ts`, `dag-graph.test.ts`): real SQLite + temp git worktrees testing contract auto-commit, downstream worktrees inheriting frozen contracts, `Todos` persistence + `updateWorkerTodos`, `complete_task` with unchecked todos, and `buildWorkerPrompt` output.
  2. `ChatHub` + `McpHttpServer` (`plan-mcp-missions.e2e.test.ts`, `mcp-http-server.test.ts`, `toolkits-schema.test.ts`, `agent-context-budget.test.ts`): `approveBuild("max")` -> **Contract Freeze** -> `launch_workers` -> worker `update_todos` -> `mission.orchestration.updated` broadcast.
  3. Desktop Orchestrator UI (`apps/desktop/src/domains/workspace/__tests__/`): rendering `OrchestratorNodeDto.todos` on **Work Slice** cards.

## Out of Scope

- Changing `1 Worker · Sequential` (`seq`) or `Parallel · Wait for Unblocked` (`dag`) to run **Contract Freeze**.
- Blocking `complete_task` when **Todos** remain unchecked.
- Cross-slice shared live todo boards (each **Work Slice** owns its own **Todos** list).

## Further Notes

- Respects ADR 0001 (ADE-owned SQLite history), ADR 0002 (Effect WS/HTTP server), and ADR 0003 (Profile role transitions from `specify` to `build`).
