# Dynamic DAG Mutations — Simple Reference Plan

- **Status**: Draft for later refinement
- **Date**: 2026-12-10
- **Goal**: Let the Leader safely add or remove work while an orchestration is already running, so it can react to worker discoveries without waiting for the run to finish or asking the human to approve a new run.

## Problem

`manage_task` currently supports only `cancel`, `retry`, and `split`. If the Leader discovers mid-run that a prerequisite is missing—such as reproducible worktree setup for a Rust + TypeScript monorepo—it cannot insert a remediation task into the live DAG. It can only split or retry existing work.

The scheduler already re-reads ready tasks after mutations, so the main work is a safe, transactional graph-editing API—not a scheduler rewrite.

## Proposed v1

### 1. Add a task after another task

Extend `manage_task` with an `add` action:

```json
{
  "taskId": "<existing-task-id>",
  "action": "add",
  "subtasks": [
    {
      "key": "fix-worktree-setup",
      "title": "Make worktree setup reproducible",
      "description": "...",
      "ownedPaths": [".agents/scripts.json"]
    }
  ]
}
```

Recommended insertion semantics: **splice**.

```text
Before: A → X → B
After:  A → X → N → B
```

Rules:

- `X → N` always exists.
- Every current child of `X` becomes a child of `N`.
- If `X` has no children, `N` becomes a leaf.
- If `X` is still running, `N` remains `pending` until `X` completes.
- If `X` is already completed, `N` may become `ready` immediately.
- New keys must be unique within the run.
- The resulting graph must remain acyclic and satisfy existing depth/fan-out rules.
- Apply the same owned-path overlap policy used by initial DAG creation.

An explicit graph-patch API can come later if splice semantics are insufficient.

### 2. Remove a task from a live DAG

Extend `manage_task` with a `remove` action. Do not physically delete task, attempt, message, or artifact rows.

Recommended behavior: **bypass and retain history**.

```text
Before: A → X → B
After:  A → B
```

| Task state | Proposed behavior |
| --- | --- |
| `pending` / `ready` | Remove its edges, bypass it, promote newly unblocked children |
| `failed` / `cancelled` | Bypass and retain the row as history |
| `running` / `parked` | Cancel the worker turn, settle the attempt, then bypass |
| `integrating` | Refuse until integration settles |
| `completed` | Policy still open; recommended default is immutable history |

Cancellation must reuse the existing worker-cancellation path. Worktrees and branches remain available for the normal sweeper; removal must not delete them directly.

## Safety invariants

1. Graph mutations are transactional and serialized per run.
2. Scheduler claims remain transactional, so a mutation cannot cause duplicate launches.
3. No mutation may physically delete attempts, messages, artifacts, or worktrees.
4. `interrupted` runs remain human-gated: no `add`, `remove`, `retry`, or `split` until Resume All. `cancel` remains available.
5. A mutation that creates schedulable work may re-arm a `failed` run, matching existing retry/split behavior.
6. Terminal `completed` runs reject mutation; start a new run instead.
7. Every accepted mutation records an audit message and broadcasts a fresh orchestration snapshot.
8. Existing receipt guarding must cover the new actions so ACP retries cannot apply the same mutation twice.

## Implementation slices

1. Add a store-level transactional `addTaskAfter` operation.
2. Add a store-level transactional `removeTaskAndBypass` operation.
3. Extend scheduler `handleManageTask` with `add` and `remove`.
4. Extend MCP schemas, parsing, forwarding, and Leader prompt documentation.
5. Ensure scheduler promotion and broadcasting work for newly inserted tasks.
6. Add tests for insertion, bypass, running-worker cancellation, validation failures, interrupted runs, duplicate receipts, and restart behavior.
7. Verify the desktop Orchestrator renders inserted and bypassed tasks correctly.

## Open decisions

1. Confirm splice semantics for `add`, or prefer branch-only/explicit edges.
2. Decide whether completed tasks may be removed as graph-only history or must remain immutable.
3. Decide whether v1 supports one inserted task or a small subgraph with internal edges.
4. Decide whether dynamic mutations require any human approval or remain Leader-autonomous within the guards above.

## Non-goals for v1

- Arbitrary UI drag-and-drop DAG editing.
- Physically deleting historical tasks or attempts.
- Reverting completed commits.
- Automatically changing setup for worktrees that already exist.
- Restarting an interrupted run without Resume All.
