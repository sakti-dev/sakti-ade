# Work Slice scheduling and storage

Read the [wave and shared guidance](README.md). Own
`apps/host-blood/src/missions/work_slices/` except `contract.blood` and
its colocated tests.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/work_slices/contract.blood` | Implement `Slices` and use a Build authorization fixture. |
| `.scratch/blood-rewrite/build/scheduler/translation.json` and `port.blood:28` | The four scheduler bodies are TODOs. A callback, non-scalar rotation, and iterator lowering block generation. The state declarations are useful as reference. |
| `crates/scheduler/src/lib.rs:111` and `crates/scheduler/tests/decisions.rs:123` | Preserve the distinction between an active slot, finished output, and an integrated dependency. |
| `apps/host/src/missions/work_slices/claims.rs:272` | Use the atomic claim as reference for the attempt fence. |

1. Materialize the same authorization twice, then attempt two claims.
   Verify the winning attempt is durable and only one receives a claim.
2. Store result and activity together. Reject a stale attempt and keep
   the successful output in `AwaitingIntegration`. `view` returns events
   strictly after the input sequence with the durable head cursor.
3. On reopen, interrupt a previously running attempt exactly once.
   Preserve its identity and queued work. Report the selector the
   integration runner should call for pending work and any migration
   needed. Coordinate its schema with the owner.

Use the single-slice state machine for this wave. Graph traversal is
future work. Keep the scheduler's report available for that later port.
