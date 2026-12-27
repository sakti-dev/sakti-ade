# Worker checkpoint runtime lane

Read [live-runtime.md](live-runtime.md) and AGENTS.md. Own
`apps/host-blood/src/workers/checkpoint.blood` and its focused tests.
Use `checkpoint_raw_mode_allowed` from the starter for both sides of
raw Git changes. Compare the original Rust
`apps/host/src/workers/codemode/checkpoint.rs` before implementing the
`host_blood.workers.Checkpoint` service.

| Input | Source |
| --- | --- |
| Worker identity | Host claim and the `CoordinationRun` in `workers/coordination.blood` |
| Registered checkout and linked worktree | `workers/run.blood` preparation and `projects/onboarding/worktree.blood` validation |
| Guarded temporary index and snapshot | `projects/onboarding/review.blood` and `missions/integration/git.blood` |

Validate the live attempt and generation before capturing a snapshot
and again before publishing its Git witness. Preserve the existing
worker finish diff from the detached base. Keep Git effects bounded and
idempotent and leave the real index and registered checkout alone. Verify
that a retry can adopt only a matching checkpoint and a stale Worker
cannot advance it. If invoking private Git plumbing requires a shared
interface change, record the proposed contract for the parent before
editing those owners' files. Leave live dispatch and integration to the
parent. Report starter usefulness, exact supported behavior and
remaining parity gaps. The parent owns builds in the shared checkout
and E2E.
