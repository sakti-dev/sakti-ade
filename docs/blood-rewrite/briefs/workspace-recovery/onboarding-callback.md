# Onboarding workspace recovery

Own the Onboarding recovery callback and its focused tests. Follow AGENTS.md
and the [workspace recovery protocol](request-journal.md).

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/transport/workspace_recovery_onboarding.blood` | Keep the Rust-document candidate query and build the scope-specific list and resume around it. |
| `apps/host/src/projects/onboarding/recovery.rs` | Match `candidate`, `reason`, `list` and `one`, including the original attempt ID and reason precedence. |
| `apps/host-blood/src/projects/onboarding/{session,sqlite,types}.blood` | Check the Blood turn document and existing launch path before binding authority. |
| `apps/host-blood/src/harnesses/providers/pi/witness.blood` | Existing local Pi witness validation. |
| `apps/host-blood/src/transport/workspace_recovery_wire.blood` | Shared row and result types, canonical request membership, and receipt read and insert. |

Model exact active-project exclusion, pending approval reason, selection and
seal checks, and stale attempts. Use an immediate writer transaction to
recheck the exact session and request before writing each receipt. Keep
filesystem and provider inspection outside that transaction. Successful
recovery needs a checked-in normal launch path and a proven pre-offer
boundary. A generic interrupted state or a matching local Pi identity
alone does not justify a successor.

Focused checks should cover Rust-document fixtures, stopped sessions,
missing proof, effect evidence, and repeated receipts after the original
attempt changes. The starter is direct SQL in the target file.
`ba.py --rustc` was skipped because the implementation depends on the Rust
document schema and SQLite, rather than an isolated Rust function.
