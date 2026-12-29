# Exploration: Eta's Agent, Captain, and DAG Architecture

Notes from a read-only exploration of `/tmp/eta` to inform how Sakti's Blood Host (`apps/host-blood`) can fold Plan, Worker, Verify, and Explore subagent execution into one unified agent runtime.

- Source repo explored: `/tmp/eta` (TypeScript/Bun monorepo: `apps/eta`, `packages/eta-core`, `packages/eta-harness`, `packages/eta-server`, SQLite via `bun:sqlite`).
- Reference overview: `/tmp/eta/docs/architecture/overview.md:7-30`, `/tmp/eta/docs/architecture/product-model.md:9`.

---

## 1. Current duplication in Blood Host

Today, `apps/host-blood` repeats the same ACP turn loop (`Adapter.next` → `agents.answer` → `AcpReply.reply` → deadline / cancel / close) across multiple roles, and repeats `ManagedProviders(...)` ~17 times:

- **Plan:** `apps/host-blood/src/transport/plan/plan_exploration_runtime.blood:77-95`
- **Worker:** `apps/host-blood/src/workers/run.blood:399-467`
- **Verify:** `apps/host-blood/src/missions/verify/review.blood:241-352`, `multi_verify.blood:624-707`, `initial_run.blood:506`, `follow_up_run.blood:80`
- **Explore subagent:** `apps/host-blood/src/toolkits/subagents/dispatch.blood:981-1034`
- **Also same shape:** Specify (`apps/host-blood/src/missions/specify/run.blood:871-908`), Onboarding (`apps/host-blood/src/transport/projects/onboarding_wire.blood:863`), Assessment (`apps/host-blood/src/toolkits/codemode/assessment_acp.blood:215-261`)

---

## 2. How Eta models Agents

### Product identity is pure data, not classes

`/tmp/eta/apps/eta/src/agents/store.ts:3-35`:

```ts
export interface AgentRecord {
  id: string;
  name: string;
  instructions: string;
  persona: string;
  runtime: AgentRuntime;
  model: string | null;
  thinkingLevel: ThinkingLevel | null;
  machineId: string | null;
  systemRole: "captain" | null;
  avatarSeed: string | null;
  avatarSeeds: string[];
  createdAt: number;
  updatedAt: number;
}
```

The source states explicitly: *"An agent is a configuration and nothing else. It does not hold sessions or conversations."* (`store.ts:5-7`). Creation is function-based (`create.ts:96-190`), not a class hierarchy or builder:
- `createAgent` validates and writes.
- `createCaptainIdentity` is the only path setting `systemRole: "captain"` (`create.ts:124-139`).
- `writeAgent` creates the row, workspace/home project, enabled plugins, and prompt history atomically.
- `deleteAgent` stops runs, invokes `ConversationPolicy` hooks, archives the home project, and deletes the row (`delete.ts:33-77`).

### Runtime is separate: one `Kernel` + `Runner`

Every agent runs on the same `Kernel` (`/tmp/eta/packages/eta-core/src/kernel/kernel.ts:87-120`) and `Runner` (`runner.ts:72-157, 491`):
- `Kernel` owns `ctx`, `persona`, `tasks`, `tools`, `config`, `inbox`, `maxTurns`.
- `Runner` owns turns, transcript, request state, abort, tool calls, and retry/compaction seams.
- External runtimes plug in via `RunDelegate` (`delegate.ts:1-58`) while `Runner` keeps lifecycle, abort, and journaling.
- `openSession` (`eta-harness/src/open.ts:333-470`) assembles journal, tools, memory, ask, compaction, and runner.

*(Note: `eta-harness/src/realm/agent.ts:36` is named `Agent` but is a JS ESM realm manager for `env.js`, not an LLM agent abstraction.)*

### Roles come from capability absence + tool overlays

Key quote from `/tmp/eta/packages/eta-core/src/kernel/kernel.ts:10-12`:
> *"what a subagent must not do is expressed as absence — its kernel simply has no goal set, no continuation driver, and no spawn tool."*

Instead of `PlanAgent` / `WorkerAgent` / `VerifyAgent` subclasses:
- Features attach through `SessionHooks` (`/tmp/eta/apps/eta/src/session-hooks.ts:13-18`): `sessionTools`, `toolMiddleware`, `askObserve`, `sessionAttach`.
- Tool dispatch selects tool packs from session metadata (`/tmp/eta/apps/eta/src/tasks/tools.ts:238-267`):

```ts
if (deps.captain?.isCaptain(meta.agentId)) return [];
const task = deps.board.find(taskId);
const executor = task === undefined ? undefined : executorOf(task);
return executor === meta.agentId
  ? runTools(deps, { agentId: meta.agentId, taskId })
  : mentionedTools(deps, { agentId: meta.agentId, taskId, ... });
```

So "role" is simply `(agent role × session kind × relation: executor / mentioned / captain)` plus prompt/persona.

---

## 3. How Eta models Captain

Captain is **an ordinary `AgentRecord` with `systemRole: "captain"`**, enforced singleton by SQLite partial unique index (`/tmp/eta/apps/eta/src/migrations/0046-captain.sql:4-7`):

```sql
ALTER TABLE agent ADD COLUMN system_role TEXT;
CREATE UNIQUE INDEX agent_one_captain
  ON agent (system_role)
  WHERE system_role = 'captain';
```

### Component split under `/tmp/eta/apps/eta/src/captain/`

| File | Responsibility |
|---|---|
| `service.ts` | Identity, direct chat, `assign` (`633`), `dispatchTask` (`1061`), `observeReviews` (`2673`), `decideOperation` (`2515`), `decideBudgetCheckpoint` (`2418`), audit |
| `tools.ts` | Coordinator-only tool overlay; active only when `meta.agentId` is Captain and outside group conversations (`102-113`) |
| `supervisor.ts` | Periodic + debounced patrol turning state changes into durable deduped review rows (`42-148`) |
| `store.ts` | SQLite persistence for assignments, targets, proposals, reviews, prompt/settings versions, coordination requests |
| `policy.ts` | Dedicated `"captain"` conversation kind (user + Captain only, hidden from list, immutable membership) |
| `pin.ts` | Strips `draft_task`/`create_task`/`update_task` from Captain sessions (`CAPTAIN_WITHHELD_TOOL_NAMES`, `18-26`) and repairs stale journal pins |
| `audit.ts` | Append-only `captain/operations.jsonl` log |

### Enforcing "coordinates, never executes"

Three layers:
1. Dedicated instructions ("You coordinate and never execute tasks yourself", `service.ts:100-110`).
2. `tasks/tools.ts:244` returns `[]` for Captain inside task sessions.
3. `captain/pin.ts:18-26` removes task-drafting tools, and `dispatch_task` only accepts non-Captain assignees (`service.ts:1094-1121`).

### Delegation, supervision, and loop guards

- **Chat delegation (`assign`):** mentions targets in a group conversation and records a `CaptainAssignment` row tracking per-target replies.
- **Tracked task dispatch (`dispatchTask`):** creates board task(s) with optional `parent`/`dependsOn` tree, timeline card, and `captain_assignment` row atomically.
- **Durable review queue (`supervisor.ts` → `observeReviews`):**
  - Emits deduped review rows (`dedupe_key` unique insert) for `task_blocked`, `task_in_review`, stalled/offline runs, pending inbox items, and assignment transitions.
  - Batches pending reviews into Captain's private conversation.
  - Retries failed `task_in_review` reviews up to `MAX_CAPTAIN_REVIEW_ATTEMPTS = 6` (`store.ts:20`).
- **Acceptance gate:** `checkedSubmission` requires the task to have been freshly read (`captain_read_task`) in the current reply (`tools.ts:318-336`). Rework wakes the executor via comment carrying `captainReviewId` (`tools.ts:337-359`).
- **Generic proposals:** `CaptainOperation` (`pending | approved | rejected | applied | failed | expired`) with `check / again / apply / created` re-validated at both proposal and confirmation time (`proposals.ts:45-68, 104-149`).
- **Loop prevention:** group/task wake budgets with Captain checkpoint decisions (`decide_budget_checkpoint`).

*(Eta's own TODO at `captain/tools.ts:99-101` notes duplicated tool/wire adapters — worth avoiding in Blood by deriving schema/auth/handler from one action descriptor.)*

---

## 4. How Eta models the DAG workflow

There is no general workflow engine. **The task board itself is the DAG.**

### Pure graph module (`/tmp/eta/apps/eta/src/tasks/graph.ts`)

All edge, cycle, derivation, and gate rules live in one I/O-free module:

```ts
export interface GraphTask {
  id: string;
  number: number;
  title: string;
  status: BoardTaskStatus; // backlog|todo|in_progress|in_review|done|blocked|cancelled
  projectId: string | null;
  workspaceMode: TaskWorkspaceMode;
  worktreeBranch: string | null;
  parentId: string | null;
}

export interface GraphEdge {
  taskId: string;
  dependsOnId: string;
  requireDone: boolean;
}
```

Rules:
- `heldBy`: own edges + inherited parent edges (`graph.ts:209-223`).
- `stateOf`: `cancelled` → cancelled; `done` → resolved; `in_review` → resolved unless `requireDone`; else waiting (`graph.ts:225-232`).
- `gate`: `resolved | waiting | broken` (`graph.ts:60-66, 234-247`).
- `checkEdge`: rejects self, dangling, cancelled, and cycles including subtask inheritance cycles (`graph.ts:251-295`).
- `derive`: parent status derived from live subtasks (`all_cancelled` → parent `blocked`).
- `derivedBase`: single same-project dependency derives worktree base from dependency branch (or `HEAD` if done).

### Persistence & monotonic run queue

- Edges: `task_dependency(task_id, depends_on_id, require_done)` (`0051-task-dependencies.sql`).
- Hierarchy: `task.parent_id` (`0052-subtasks.sql`).
- Queue: `task_run` rows (`queued | starting | running | completed | failed | interrupted`) — *"a run is a row, and the table is the queue"* (`runner.ts:35-42`). Transitions are strictly forward-only (`tasks/runs.ts:14-16`).

### Deterministic `pump()` scheduler (`tasks/runner.ts:2766-2891`)

Explicit queue-reason precedence:
1. `machine_offline`
2. `task_busy`
3. `waiting_deps` (takes no machine slot)
4. `machine_full` (`maxActiveRuns`, default 2)

Key behaviors:
- Only *start-work* runs wait for deps (`waitsForDeps`); comments/mentions/continuations do not (`runner.ts:2747-2756`).
- Only leaf tasks run; parent tasks with subtasks derive status instead.
- Cancelling a dependency blocks dependents (`dependency_cancelled`) instead of cascading cancellation; cancelling a parent cancels unfinished descendants.
- Infra failures (`restart`, `link_lost`, `dispatch_timeout`, `network`) retry **once** automatically on the same session; model/config failures block immediately (`runner.ts:180-195, 2947-2988`).
- Startup recovery marks leftover `starting`/`running` runs as failed with retryable `restart`.
- Executors cannot self-accept (`in_review`, `done`, `cancelled` are blocked); `finish_task` submits to `in_review` or `blocked`. No auto-merge — PR/CI state is observed via external watches (`wait_external`).

*(A separate session-local step checklist exists in `eta-core/src/kernel/tasks.ts`: `dependsOn`/`blocks`, cycles only warn, nothing auto-executes.)*

---

## 5. Applying this to Blood Host (`apps/host-blood`)

Blood structs hold pure data (no capturing closures), and behavior/effects live in `service` + `layer`. Eta's separation maps straight onto Blood:

```text
apps/host-blood/src/agents/
├── runtime/
│   ├── spec.blood         # AgentSpec + pure builder methods + RolePreset
│   ├── observer.blood     # service AgentObserver (cancel, deltas, codemode)
│   ├── runner.blood       # ONE run_agent(spec) loop + AgentOutcome
│   └── provider.blood     # Single ManagedProviders / env config helper
├── adapter.blood          # existing Adapter service
├── codemode_bridge.blood  # existing answer() + TurnTransport + Ledger
└── ...                    # catalog, profiles, preferences, provider_list
```

1. **Split config/spec from execution:** `AgentSpec` is pure data (role preset, `RunRequest`, `TurnGrant`, binding, deadline, tool allow/deny lists); `run_agent(spec)` owns the single ACP loop (`Adapter.start` → `defer close` → deadline/cancel → `agents.answer` → `AcpReply.reply` → `AgentOutcome`).
2. **Roles as presets + capability absence:** Plan, Worker, Verify, Explore, and Captain become presets defining `(role, allowed_tools, withheld_tools, prompt_sections, workspace_policy)` — backed by service-level checks.
3. **Domain hooks via `AgentObserver` service:** tiny per-domain layers handle SQLite cancellation, text deltas, and codemode journaling without copying the loop.
4. **Keep domain state machines separate:** `src/plan/`, `src/workers/`, `src/missions/verify/`, and `src/toolkits/subagents/` keep their own tables, approval gates, and recovery rules.
5. **Future DAG/supervision ideas to explore:**
   - Extract a single pure graph module (edge rules, cycle checks, `gate`, parent derivation) if unifying `missions/work_slices/` and `missions/delivery/`.
   - Consider deduped review rows + attempt ceiling + wake budgets for Captain/Leader supervision.
   - Derive tool schemas, auth checks, and wire adapters from one action descriptor (avoiding Eta's `captain/tools.ts:99-101` duplication).
   - Generic proposal records (`pending | approved | rejected | applied | failed | expired`) re-validated at confirm time.

---

## 6. Open questions to explore next

- What exact fields belong on `RolePreset` vs `AgentSpec` for Plan, Worker, Verify, Explore, Specify, Onboarding, and Assessment?
- Should `AgentObserver` emit structured events matching `conversations.Activity` directly?
- Which other external codebases or concepts should we compare before finalizing `src/agents/runtime/`?
- How should restricted Worker permission continuations (`workers/permission_continuation.blood`) fit into `AgentOutcome` (e.g., a `.Paused { reason }` variant vs restarting a new turn)?
