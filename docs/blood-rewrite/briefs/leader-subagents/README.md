# Leader tools and subagent continuity

Baseline `f608046b`. Follow [the worker guide](../README.md).
Use the Rust production bindings listed in [MAP.md](../../MAP.md).
Each lane uses scoped authority from the current Host turn. Record any
required Rust-only lifecycle identity or provider behavior in the lane brief.

| Lane | Rust reference | Acceptance |
| --- | --- | --- |
| Captain inventory and Worker observation | `apps/host/src/plan/codemode.rs`, `apps/host/src/toolkits/worker_observation/` | Observe a scoped Mission and its active Worker, page through the same attempt, and deny an unrelated Project. |
| Leader coordination and Worker replies | `apps/host/src/missions/specify/bindings.rs`, `apps/host/src/workers/codemode.rs` | Observe the active slice, deliver one message per request, record a Worker report and enforce its checklist. |
| Subagent journal and restart | `apps/host/src/toolkits/subagents/continuity.rs`, `recovery.rs` | Deduplicate admissions, fence a replaced attempt, and recover interrupted state through existing journal tables. |
| Subagent tool dispatch | `apps/host/src/toolkits/subagents.rs`, `apps/host/src/toolkits/codemode/supervisor.rs` | Run General and Explore fake ACP turns through the correct parent grants and reject controls from a foreign parent. |

Parent owns role installation and Iroh acceptance. Keep SQLite and provider
implementation lanes separate. Prepare in-place starters and per-lane briefs
before dispatch.

The parent prepared `apps/host-blood/src/toolkits/subagents/contract.blood`.
Journal owns `admit_child(path, assignment) -> Admission`,
`claim_child(path, parent, child_id, attempt_id) -> bool`,
`settle_child(path, parent, child_id, attempt_id, status, result_json) -> bool`,
and `recover_children(path, ended_ms) -> u64`, failing with `JournalError`.
Keep these APIs available for parent integration. Dispatch builds the
`Assignment` with a revalidated parent and frozen grants. Give parent the
dispatch entry point and the background scheduling seam. Keep any caller
that depends on a sibling's unfinished API in the brief until both sides
compile.

- [Captain inventory and Worker observation](observation.md)
- [Leader coordination and Worker replies](coordination.md)
- [Subagent journal and restart](journal.md)
- [Subagent dispatch](dispatch.md)

The starter package passed `blood check --all-errors`. After repairing
the pinned nightly toolchain, `ba.py translate --rustc` emitted one
Worker ID byte predicate with zero TODOs or diagnostics. Its three ASCII
ranges and two punctuation comparisons match `valid_id` in the in-place
starter. The numeric verifier has no ABI for this predicate. State
changes and provider transport are hand-written.
