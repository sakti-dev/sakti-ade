# Assessment reservation producer

Use `assessment_reservation_base` in
`apps/host-blood/src/transport/assessment_reservation.blood`. Port the
original reservation from Rust `toolkits/codemode/assessment/journal.rs`.
Load the current Worker or Merge assignment, derive the seal, allocate
Host-issued IDs, and create a private empty cwd under the matching base.
Pin the directory identity before `reserve_assessment_attempt`. On failure
clean up only the newly created empty directory. Return the binding and
frozen instructions/prompt needed by `run_reserved_assessment_attempt`.

Own the new module and adjacent tests. Prove stale owner refusal, private
directory identity and duplicate parent fencing. Keep Iroh routes, launch,
and recovery dispatch with integration. The starter is direct storage and
filesystem wiring. Parent compiles and runs E2E.
