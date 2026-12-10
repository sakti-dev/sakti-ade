# 0005: Hard-Park Restarted Runs and Resume Attempts in Place

- **Status**: Accepted
- **Date**: 2026-12-10

## Context

ADR-0004 made boot recovery settle stale attempts and re-arm their tasks. That prevented duplicate launches, but it also threw away the attempt identity that Resume All needed: a restarted Mission received fresh attempts, fresh worker workspaces, and fresh worktrees. The Leader could then interpret the parked rows as permission to call `manage_task retry`, creating a restart → retry → restart loop instead of waiting for the human.

T3 Code can opt into automatic continuation after restart. Sakti's product contract is stricter: a server restart must never resume delegated work on its own. The human presses **Resume All**.

## Decision

1. **Restart is a hard park, not a failure.** Startup recovery stamps a new runtime epoch and moves stale `starting`, `running`, and `parked` attempts to `interrupted`. It preserves the attempt row, worker workspace, worktree, branch, and saved harness session. The run becomes `interrupted`; pending Leader wakes stay undelivered, and no scheduler or Leader turn may move the run until the human resumes it.
2. **Interrupted is a durable live-but-unschedulable state.** Migration 23 widens the run and attempt CHECK constraints and adds `revival_count` / `last_revived_at`. Interrupted attempts are protected from reaping and worktree sweeping, but they do not hold capacity and cannot be completed or failed as though a harness were still attached.
3. **Resume All revives the existing attempt in place.** `resumeRun` compare-and-sets each interrupted attempt back into the launch pipeline using the same attempt, workspace, worktree, and branch. It does not create a replacement attempt. Revival is serialized per Mission, bounded by `maxConcurrent`, and stops at `MAX_REVIVAL_CHAIN = 3` with a `revive.loop_guard` log rather than looping forever.
4. **The saved harness session is preferred, not required.** `startWorkerTurn` uses the existing ChatHub session path: restore the saved ACP session when possible, otherwise open a fresh session in the same worktree with the SQLite handoff. A fresh session is a continuity fallback, not a new orchestration attempt.
5. **Parked questions are re-briefed, not continued.** An interrupted attempt whose task is `parked` revives as `parked`; Resume All redelivers its pending Leader brief (or re-wakes the Leader with the retained question). The worker receives no generic continuation turn and keeps waiting for the Leader's reply.
6. **Running work receives a continuation brief.** The prompt names the existing task, attempt, worktree, and owned paths, and warns that pre-restart commands may have completed or may still be running. The worker verifies state before repeating side effects.
7. **Leader mutations cannot bypass the human gate.** While a run is `interrupted`, `manage_task retry` and `manage_task split` refuse with an instruction to press Resume All. Cancellation remains available.
8. **The UI names the state.** Interrupted attempts project to a distinct Orchestrator DAG badge and expose **Resume All**. The existing **Retry failed** action remains for genuinely failed runs.
9. **A pending Adversarial Review is delegated work too.** If the final merge landed before restart but its review turn was not accepted, recovery preserves the completed slices and holds the run as `interrupted`. The watchdog cannot deliver the review. **Resume All** releases only the pending review; it does not reopen a worker attempt. This does not delay reviews earned during uninterrupted execution.

## Considered Options

- **Auto-continue after restart, as T3 Code can do.** Rejected as the default because it can resume delegated side effects without a present human. It remains a possible future opt-in, not an implicit recovery behavior.
- **Settle stale attempts as failed and launch fresh attempts on Resume All.** Rejected because it discards worktree and session continuity, repeats setup, and invites the Leader to retry rows that only look failed.
- **Keep the run `running` while reviving individual attempts.** Rejected because a readable `running` run is schedulable; the hard park must be visible and enforced by the same status checks that govern claims.

## Consequences

- A restart now produces an explicit, actionable interrupted state instead of a mixture of failed tasks and automatic Leader retries.
- Resume All preserves expensive worktree setup and harness context, reducing duplicated work and making continuation match what the human saw before the restart.
- The revival counter is a safety valve, not a retry budget: reaching it requires investigation instead of another automatic cycle.
- Session restoration can still fail. ChatHub first opens a fresh session in the preserved worktree; if turn delivery itself fails, the scheduler cancels the revived attempt without failure credit and creates a fresh attempt on the same worktree and branch. Filesystem state survives both fallbacks.
- Migration 23 rebuilds the orchestration run and attempt tables to change SQLite CHECK constraints; deployment must preserve the existing database file and verify the migration on a copy first.
