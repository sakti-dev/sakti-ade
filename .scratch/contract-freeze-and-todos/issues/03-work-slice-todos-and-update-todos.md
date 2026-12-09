# 03: Work Slice Todos Persistence, update_todos MCP Tool & Snapshot

**What to build:** **Work Slices** (`TaskSpec`) accept an ordered `todos?: string[]` checklist persisted per task in SQLite as `{ content, status }[]`, rendered into `buildWorkerPrompt` with `update_todos` instructions, updatable live by **Workers** via `WorkerToolkit` `update_todos` (broadcasting `mission.orchestration.updated` with `OrchestratorNodeDto.todos`), while `complete_task` succeeds even if some **Todos** remain unchecked.

**Blocked by:** 01: Contract-Aware Worker Prompt & Mission Branch Auto-Commit

**Status:** ready-for-agent

- [ ] `TaskTodoItemDto` (`{ content: string; status: "pending" | "in_progress" | "completed" }`) and `OrchestratorNodeDto.todos` are defined in `protocol.ts`.
- [ ] `TaskSpecInput` / `NormalizedTaskSpec` in `dag-graph.ts` support optional `todos?: readonly string[]`, and `orchestration_tasks.todos_json` is persisted via SQLite migration and `OrchestrationStore`.
- [ ] `DagScheduler` exposes `updateWorkerTodos({ workerWorkspaceId, todos })`, projects `todos` onto `OrchestratorNodeDto`, injects **Todos** + `update_todos` guidance into `buildWorkerPrompt`, and allows `complete_task` with unchecked todos.
- [ ] `WorkerToolkit` (and `tools.ts` / `mcp-server.ts` / `mcp-tool-exposure.ts`) exposes `update_todos({ todos })`, calling `DagScheduler.updateWorkerTodos` and broadcasting `mission.orchestration.updated`.
- [ ] Verified in `dag-graph.test.ts`, `orchestration-store.test.ts`, `dag-scheduler.e2e.test.ts`, `toolkits-schema.test.ts`, and `mcp-http-server.test.ts`.
