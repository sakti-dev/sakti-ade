# Persist and validate verification checks

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/specify/{contract,validation,sqlite}.blood` | Keep the optional check in canonical content and review readback. |
| `apps/host-blood/src/missions/verify/{check,multi_verify}.blood` | Match the existing pinned-base script policy and run it across all Project candidates. |
| `crates/protocol/src/specify.rs` | Reference DAG and portable relative script path validation. |

Own `specify/validation.blood`, `specify/sqlite.blood` and the affected
colocated validation/lifecycle tests. Keep the frozen contract fields.
Validate a portable relative path and only `source=pinned_base`.
The multi-Project Blood runtime applies one approved script to all
Project candidates. This is an intentional extension of the Rust check
model, so compare only the shared DAG rules in the differential harness.
Read old revisions without a check and keep the same optional default.
Save and read back the approved check without changing its path. Reuse
existing validation error codes if possible. First test: valid pinned
check round-trips and traversal or unsupported sources fail. Put the
thin DAG verifier adapters and cases in wave scratch, with reproduction
commands in a handoff. The coordinator runs shared-checkout checks.
