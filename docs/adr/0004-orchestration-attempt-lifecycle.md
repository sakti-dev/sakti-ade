# 0004: Orchestration Attempt Lifecycle: Claim, Settlement, and Recovery

- **Status**: Accepted
- **Date**: 2026-12-10

## Context

Sakti Code runs a Mission as a DAG of worker attempts: the Leader LLM decomposes work into tasks, and the scheduler drives each task through claim → dispatch → settle (spawn a worker harness in its own git worktree, deliver its turn, settle the attempt on completion or failure). Durability lives in SQLite (runs, tasks, attempts, messages), but liveness was tracked in unguarded in-memory state: DB rows, in-memory maps, and live harness processes were three sources of truth with nothing reconciling them, and settlement paths multiplied across ~9 call sites that each did "mutate task → schedule → swallow errors".

Five failure classes motivated this work:

1. **Runs stuck `running` forever.** A settlement pass that left every task terminal with at least one `failed` still left the run row `running`, claiming work was scheduled when only a human resume could move it.
2. **Parked attempts never resumed after a crash.** Boot recovery settled only `starting`/`running` attempts and `resumeRun` only reset `failed` tasks, so a parked task was in no recovery set and wedged forever after a restart.
3. **Boot-recovery gaps.** `recoverActiveRunsOnStartup` could race `resumeRun`, a fresh attempt could be falsely settled as "server restarted", and an attempt killed mid-merge left a merged branch recorded as failed.
4. **Stale worker worktrees.** Cleanup results were discarded by callers, parked attempts were never cleaned, and nothing reconciled the worktrees directory against attempt rows.
5. **Leader wake briefs lost across restarts.** The wake queue was in-memory, capacity 3, drop-oldest: a restart silently discarded every undelivered escalation.

### The incident (2026-12-09)

"Resume All" failed to visibly resume workers on a live Mission. Boot recovery had correctly settled three interrupted attempts as `failed`; Resume All reset them to `ready`; but the resume loop's first launch blocked roughly a minute on a cold dependency install inside a serialized launch loop, so the other ready tasks waited behind it.

Meanwhile the Leader, reading DB rows that said the workers were not running, called `manage_task retry` twice on the same task within 300 ms. `retryTask` reset the task to `ready` with no live-attempt check, and the resume loop's stale ready-snapshot then launched further duplicates on top of the live attempts.

The duplicates died as turns ending without `complete_task` or `message_leader`, and each death rewrote its task's status again.

Root defects: serialized launches with blocking per-worktree setup; no duplicate-launch guard (blind retry, stale snapshot, concurrent schedulers racing); launch failures swallowed by `Effect.ignore`. The amplifier: any duplicate's death rewrote its task's status unconditionally, reopening a task that still had a healthy worker and feeding the attempt storm.

The reliability overhaul (17 tasks on main, 16 commits; the final code task is `ccc85f0`, closed out by a verification gate) replaced these invariants with the decisions below.

## Decision

1. **Claim/dispatch/settle discipline for attempts** (`orchestration-store.ts`, `dag-scheduler.ts`):
   - Migration 19 adds a unique `(task_id, attempt_number)` index and a partial unique index over live attempts; migration 21 extends the partial index to `parked`.
   - `claimTaskForLaunch` is one `BEGIN IMMEDIATE` transaction: the run must still be schedulable (`running`/`paused`/`integrating`), a capacity slot must be free, the task must hold no live attempt, and the task must still be `ready`.
   - The claim computes `attemptNumber = max+1` inside the transaction, so two schedulers can never mint the same number.
   - The task flips `ready -> running` through a guarded transition; a claim that loses a race refuses instead of overwriting a live worker.
   - `starting`/`running`/`parked` are live (a harness is attached); only `starting`/`running` consume a launch slot, because a parked worker waits on a Leader reply rather than working.
   - `scheduleReadyTasks` is serialized per run by a keyed lock and re-reads ready tasks every iteration, so no stale snapshot survives a slow launch.
   - `claimLaunch` claims synchronously, then `prepareAndStart` forks per attempt: git worktree, codedb seed, setup install.
   - The preparation fiber heartbeats the attempt before each slow step, so the reaper measures silence, not a legitimate install.
   - The struggle watchdog registers only after dispatch: a multi-minute install is not a struggling worker.
   - The hub's `startTurn` marks an attempt dispatched only when a real turn exists (`sent`); a queued prompt stays `starting` until the drain delivers it.
   - `recordAttemptFailure` settles only a live attempt and is idempotent on terminal rows, so a raced turn-end plus a watchdog settles once.
   - The task reopens only when the failing attempt was its last live one and the task is `running`/`parked`; `completed`, `integrating`, and `cancelled` are never reopened by a late failure.
   - Each failure increments `failureCount`; at `maxRetries` the circuit breaker trips (attempt `circuit_broken`, task `failed`), which is the breaker on repeated non-reporting turns.
   - `retryTask` works on `failed` tasks only and refuses live workers (parked included), naming the live attempt and the actionable alternative (`message_worker`, or cancel first).
   - The same contract ships in every leader prompt builder (`ORCHESTRATION_DISCIPLINE_SECTION`), so a dag-mode Leader reads the retry rules before its first tool call.
   - Former `Effect.ignore` launch and settlement sites log through `logSchedulerError` instead of swallowing failures silently.

2. **Runtime-epoch fence for boot recovery** (`recoverActiveRunsOnStartup`):
   - Migration 19 adds the `orchestration_runtime` singleton and a `runtime_epoch` column on attempts.
   - Recovery stamps a fresh epoch first, then settles live attempts stamped with any other epoch, making "started by a previous process" checkable instead of assumed.
   - A stale epoch cannot double-drive a run: its attempts are settled, and claims wait behind a bounded recovery gate (60s timeout with a logged fallback, since CAS settlements make proceeding safe).
   - Same-epoch attempts are kept and marked `liveness: unverifiable`: their liveness is unverifiable but theirs, and killing them would abort work still running.
   - A `parked` attempt at recovery settles `cancelled` (a restart is neither the worker's fault nor a circuit event) with its task re-armed to `ready` and a durable message telling the human to resume the run.
   - An attempt killed mid-integration is resolved against git (`git merge-base --is-ancestor`): a worker branch already an ancestor of the Mission branch means the merge landed, so attempt and task complete instead of re-running merged work.

3. **Worktree lifecycle: the SWEEPER owns removal** (`worktree-sweeper.ts`):
   - The reaper (`attempt-reaper.ts`) only settles rows; it never touches worktrees.
   - `sweepOrphanedWorktrees` diffs `git worktree list --porcelain` and the workers-root directories against attempt rows.
   - Paths are grouped by resolved path, not last-row-wins: a conflict repair deliberately reuses its predecessor's worktree, so one directory can carry a settled row and a live one.
   - A path is removable only when every attempt sharing it is settled and unreleased; all rows sharing it are marked released together.
   - Live (`starting`/`running`) and parked attempts are never touched.
   - A row-less directory younger than a 10-minute grace is left alone: a launch creates its worktree before it records the attempt, and a sweep in that window would delete work a live launch is about to use.
   - The branch ref is always kept: a branch with no worktree is harmless, a deleted one is not recoverable.
   - A removal failure is reported in `kept` rather than thrown, so the next sweep retries it.
   - The reap runs on the 15s watchdog tick (`WATCHDOG_SWEEP_INTERVAL_MS`); the worktree sweep runs at boot and hourly.
   - Reaper deadlines are derived from real steps: `starting` = worktree-setup timeout + codedb-seed allowance + slack; `running` = 30 minutes without activity.

4. **Durable Leader wakes** (`recordPendingWake`, `deliverQueuedLeaderWake`):
   - Every escalation writes an `orchestration_messages` row before delivery: `deliveryState: "pending"`, `sender: "watchdog"`, a wake marker in metadata.
   - The row flips to `delivered` only when the Leader's turn is created; a forked fiber is not delivery.
   - A wake dropped by an active turn stays `pending`, and the drop is logged instead of silent.
   - `endTurn` drains queued and pending wakes on every turn end, including `error`/`cancelled`/`interrupted` turns, because a crashed harness is exactly the state that leaves briefs behind.
   - The drain is bounded per pass (3) and logs the remainder instead of dropping it.
   - Boot redrive replays `listPendingWakes` for runs that are schedulable or `failed`; a wake that fails delivery again stays pending for the next boot.
   - A `failed` run's briefs stay deliverable because the Leader's "Retry failed" decision is what revives the run, and `deliverQueuedLeaderWake` finds it via `getRevivableRun`.
   - Only a `completed` run closes its pending briefs: a terminal run has nobody left to wake.

5. **Run-status repair** (`settleRunAfterTerminalPass`):
   - When a settlement pass leaves every task terminal with at least one `failed`, the run itself becomes `failed` with a durable verdict message naming the failed task keys and stating that Resume All revives the run.
   - `integrating` is deliberately not a terminal task status, so a run mid-merge is never closed under it.
   - All-`completed` runs keep the existing completion path; all-`cancelled` runs keep their status so the cancellation stays visible.
   - `resumeRun` (serialized per Mission by a resume lock) flips a `failed` run back to `running` before resetting its failed tasks, so Resume All visibly revives a fully-failed run.
   - `manage_task retry` and `manage_task split` likewise re-arm a `failed` run to `running` before rescheduling, so the fresh claim is not refused as unschedulable.

## Consequences

- **Pros**:
  - The duplicate-attempt class is structurally impossible: unique indexes plus a transactional claim plus CAS settlements, instead of "hope the fiber doesn't get racing company".
  - Every settle path notifies, re-dispatches, and cleans up: a reap stops the harness, releases the workspace, records the death, reschedules, and wakes the Leader when the task is wedged.
  - Restarts reconcile: epoch fence, parked revival, merge reconciliation, wake redrive, and run-status repair at boot; a parked worker is never a failure credit.
  - Leaders see truthful status (capacity, phase, idle age) and truthful refusals, so a busy install no longer reads as a dead worker, and the Leader stops amplifying failures with duplicate retries.
  - Leader tools are receipt-guarded, so an ACP retry of the same call replays its stored result instead of re-executing the mutation.
- **Cons**:
  - Migrations 19–22 and the guarded transition helpers must stay in sync with every new status edge; an illegal edge now throws `LifecycleConflictError` where it used to silently overwrite, and callers must treat refusals as expected outcomes.
  - Worktree removal is deferred to the sweeper, so a settled attempt's directory can outlive its row briefly (bounded by the sweep interval or the hourly pass).
  - A `failed` run keeps its pending briefs until delivered or the run completes; a Leader that never turns keeps the ledger pending across boots.
  - Liveness for same-epoch attempts at boot is reported as unverifiable rather than resolved: the fence reports the ambiguity instead of guessing.
  - Claims and resumes wait on the recovery gate; normally instant, but a stalled recovery delays them up to the bounded timeout.
