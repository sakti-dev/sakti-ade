# Durable Worker commands

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/delivery/recovery_contract.blood` | Use the supplied WorkerCommand and request types. |
| `apps/host-blood/src/missions/work_slices/{multi_scheduler,recovery_rules,contract}.blood` | Keep the generated admission helpers. Extend the scheduler and use the existing Claim.generation default. |
| `.scratch/blood-rewrite/mission-recovery/typed/translation.json` | Typed projection details for the two admission predicates. |
| `apps/host/src/workers/execution/{http,store}.rs` | See Action::Control, resume_user_pause and attempt journal conventions. |

Own the multi-scheduler, the recovery rules, and their colocated tests.
Expose `control_worker(path: str, mission_id: str, attempt_id: str, command: WorkerCommand, request: WorkerCommandRequest, ts_ms: u64) -> bool`
with Fs and Clock if needed and the existing delivery Error. True means a
fresh command, false means identical replay. Request IDs are UUIDs scoped
to Mission. Different payloads with a used ID fail RequestIdConflict.

Keep the existing slice and attempt CHECK constraints. Add a control
table for pending intent, run generation, and requeue bookkeeping.
Existing rows have generation zero. Pause or cancel on a running slice
records intent. The run remains in its capacity slot until the worker
returns, at which point discard its outcome and settle intent. The
coordinator will wire a cooperative poll if the Worker has a safe hook.
A pending cancel can supersede pause. On restart settle pending intent
before exposing an interrupted run. Projecting paused and cancelled via
interrupted state plus stable error codes avoids rebuilding old tables.
Allow cancellation of paused or interrupted attempts.

Resume on paused or interrupted requeues the same attempt, worktree
and original base. Require the project tip still matches that base and
fence old finish calls with Claim.generation. A resumed claim must not
lose edits or be silently rebased. Retry on failed or cancelled
requeues a new attempt with the current tip. Keep the old row and draft.
Never requeue integrated or awaiting-integration slices. Read attempt
and claim status in the same SQLite transaction as writes and reject
cross-Mission commands. Replayed commands must never mutate state twice.
Use existing journal terminal/start events. First test a pause racing a
successful finish, resume with the same ID at a greater generation, then
reject the older outcome. Also cover retry, restart and replay.
