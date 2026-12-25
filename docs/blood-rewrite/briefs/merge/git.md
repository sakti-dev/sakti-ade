# Merge Git effect and recovery

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/merge/contract.blood` | Implement `Git.Host` in `merge/git.blood`. |
| `apps/host/src/missions/merge/git.rs` | Follow `inspect`, `apply`, and `observe`: prepared ref transaction, checkout safety, witness reconciliation. |
| `apps/host-blood/src/projects/onboarding/review.blood` | Existing Blood Git process limits and safety guards. |
| `apps/host-blood/src/missions/integration/git.blood` | Mission ref is `refs/heads/sakti/blood-missions/<build_id>`. |

Only edit `merge/git.blood` and own colocated tests. Resolve Project through
the registered store. Validate UUIDs, full OIDs, and a direct local heads ref,
then pin both refs and exact commit ancestry. Refuse dirty/foreign target
checkouts and in-progress Git operations. A plausible Git result without
the exact witness is not evidence of this request.

Use a Git `update-ref --stdin` transaction with CAS on the target and
creation of `refs/sakti/mission-merge/<request_id>/<project_id>`. Verify the
Mission ref in the same transaction so it stays pinned through commit. For the
clean registered checkout, stage a two-tree `read-tree -m -u old new`
only after prepare acknowledges both ref locks, then recheck checkout
contents and the pinned Mission ref before committing. Scope to the
registered checkout on the target branch and fail closed on intermediate
states. Observe the exact witness and clean applied checkout on replay.
Do not reset the user index on failure. Reuse existing guarded Git logic
where possible. If the interactive API needs documentation, use
`blood map --sig std/sys.blood` and the existing ACP process adapter.

First check publishes a reviewed fast-forward in a real disposable Git
repository, then repeats it and observes the same commit. Check stale target
or dirty checkout refusal. The integration owner runs checks.
