# Active Build handoff

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/tests/cutover_fixture.py` | Real Rust-written state with a ready Build, interrupted graph generation, frozen Specification and worktrees. |
| `apps/host-blood/src/missions/lifecycle/lifecycle.blood` | Existing Resume All receipts and legacy blocker. |
| `apps/host-blood/src/missions/work_slices/multi_scheduler.blood` | Existing graph admission, claims and all replay gates. |
| `apps/host/src/missions/work_slices/store.rs` | Rust generation ledger and state mapping. |

Own Mission Build, lifecycle and Work Slice domain changes, plus
`transport/lifecycle_runtime.blood` and focused tests. Keep parent E2E
files and shared worker runtime untouched. Implement a durable bridge
for a Rust-written active Build that has an interrupted Leader before
any Work Slice effect. Preserve Build ID and pins. Derive a valid graph
from the approved Specification or run the agreed graph planning seam.
Never infer arbitrary work or reapprove an existing Build. Reuse the
existing recorded Build ref/worktree if its identity and commit match.
Commit admission and conversion receipt transactionally. Exact request
replay can resume the same operation and cannot duplicate Git effects.
Refuse later unsupported or ambiguous state explicitly. Reference
wire request `{"method":"POST","path":"/v1/missions/<id>/resume-all","body":{"request_id":"<uuid>"}}`.
First tests cover supported conversion, conflicting replay, stale
Git pins and a resumed second invocation. Tell parent the exact changes
needed to turn the packaged fixture from expected refusal into Done.

Use `apps/host-blood/src/missions/lifecycle/handoff_contract.blood` as
the in-place starter. Its generated row predicate is in
`.scratch/blood-rewrite/host-handoff/typed/port.blood`. The parent ran
`python3 .agents/skills/blood-anything/scripts/ba.py translate .scratch/blood-rewrite/host-handoff/rules.rs .scratch/blood-rewrite/host-handoff/typed --rustc`.
One body generated, zero blocked or diagnostics, generated package
passed `blood check`. No runtime comparisons ran. The predicate checks
only the generation row. Keep complete evidence checks at admission.
