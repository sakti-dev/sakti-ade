# Specify lifecycle and persistence

Read the [wave boundaries](README.md#integration-boundaries) and
[Specify service](../../../../apps/host-blood/src/missions/specify/contract.blood).
Own `apps/host-blood/src/missions/specify/` except `contract.blood`.
Use the [Rust Specify store](../../../../apps/host/src/missions/specify/store.rs)
and [Host schema](../../../../apps/host/reylo/schema.sql).

For proposal validation, start from
[Rust content validation](../../../../apps/host/src/missions/specify/context.rs),
[the proposal tool schema](../../../../apps/host/src/missions/specify/bindings.rs),
and [the protocol's orchestration validation](../../../../crates/protocol/src/orchestration.rs).
Use these as the checklist for bounds, membership, dependency references,
and error cases. Keep the test inputs and expected errors alongside the
Blood validator.

The local Blood Anything typed driver now builds through Forge with its
pinned nightly. The prototype translated 25 of 38 instrumented function
bodies in `sakti-protocol`, including 17 of 29 in `specify.rs` and
`orchestration.rs`. The core `validate_deliverables` and cycle check
were TODOs. Use the generated report to find reusable helpers and keep
the Rust checklist for the missing validators. Compile each selected
helper in the Host before relying on it. The generated package passed
`blood check` after two manual ownership fixes. The standalone generated
`bounded` predicate also passed a focused test for blank, oversized,
and multibyte input.

1. Seed an approved single-Project delivery Mission in a disposable
   database. Accept a turn, reopen, and replay it without another queued
   row. Reject overlap and conflicting reuse. Preserve exact text.
2. Write transcript and activity in the same transaction. Recover queued
   work and mark interrupted active turns while retaining partial text.
   Reject worker results scoped to another turn.
3. Validate and persist `specify.propose` for the active running attempt.
   Save a revision with bounded Markdown, participating Project and
   deliverables. Check deliverable ownership and dependency references.
   Publish review only after successful completion and keep interrupted
   partial transcripts.
4. Confirm the exact current revision. Test stale revision refusal and
   idempotent confirmation across restart. Return the saved result to the
   Iroh caller. The wave ends at review confirmation.

Hand off the concrete layer and APIs the turn runner needs for start,
append, finish, and recover. Describe how adopted Rust rows are handled
and identify any schema change for the integration owner.
