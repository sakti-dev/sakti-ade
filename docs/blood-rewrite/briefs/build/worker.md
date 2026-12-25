# Worker and owned worktree

Read the [wave and shared guidance](README.md). Own
`apps/host-blood/src/workers/` except `contract.blood`. Keep tests in
`src/workers/__test__/`.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/workers/contract.blood` | Implement `Worker.run` for the Host-issued claim. |
| `apps/host-blood/src/workers/worktree.blood:11` | Keep `worker_scope` as the claim consistency check. Recheck the durable attempt before workspace I/O. |
| `apps/host-blood/src/workers/worktree.blood:32` | Call `provision_worker_worktree` with a registered checkout resolved by the Host. It checks the frozen base and uses the attempt as the worktree key. Provide `WorkerDraftRoot` and `Worktree.Host`, then reopen the returned draft. |
| `apps/host-blood/src/workers/__test__/worktree_tests.blood:25` | Run the starter tests first. Extend them with a disposable Git checkout to verify on-disk behavior. |
| `apps/host-blood/src/missions/specify/run.blood:108` | Reuse the fake ACP and Code Mode turn pattern. |
| `apps/host-blood/src/toolkits/workspace/contract.blood` | Bind the writable mount to the current attempt and assigned Project. |
| `apps/host/src/missions/work_slices/trees.rs:19` | Reference for an attempt-owned path. |

The starter is checked Blood code in the target module. The translator
produced no relevant process or Git body. This lane uses the existing
Blood worktree and provider adapters.

1. Run `blood test src/workers/__test__/worktree_tests.blood` in the
   pinned shell from `apps/host-blood`. The fixture already checks
   claim identity and the frozen-base fence. Add a real temporary Git
   checkout and assert reopen preserves draft edits, checkout, and base.
   The starter refuses a checkout whose head has advanced. Use a
   `BaseUnavailable` result for that case in this slice.
2. Implement `Worker.run`. Resolve the Project from the claim and run
   fake ACP with bounded Code Mode workspace tools. Test wrong Project
   and stale-attempt refusal. Keep workspace writes inside the controlled
   test flow while descriptor-relative containment remains open.
3. Return a bounded relative-path diff as `Finished`. A failed run
   preserves its worktree and reports a typed outcome. Scheduling
   commits the result. Hand off the runtime configuration and focused
   commands that integration should use.
