# Mission storage

Read the [wave boundaries](README.md#handoff-boundaries) and [SQLite notes](../../SQLITE.md).
Own `apps/host-blood/src/projects/onboarding/sqlite.blood`, storage tests in
its `__test__/`, and changes to the Host's Reylo migrations, schema, lock,
and migration tests. Coordinate generated migration metadata with the
integration owner before writing it.

1. Start with a migrated throwaway database. Prepare twice and reopen with
   a new connection. Assert a single durable Setup Mission for the Project
   and verify its workflow and Project association against the Rust
   Onboarding persistence model.
2. Provide the schema through the normal Host migration flow. Cover a
   fresh database and an upgrade from the prior tracked schema. Preserve
   existing Rust Onboarding data and permissions. Keep SQL compatible
   with the pinned Blood SQLite engine and verify real reads and writes.
3. Save the Host-owned draft identity, current turn, review, and approval.
   Update the transcript and activity journal atomically. Retain committed
   text when restart interrupts an active attempt. Reject stale attempts
   and approvals before they can advance state.
4. Record completion with the review identity and applied commit OID.
   Test normal replay and the gap where Git succeeds before SQLite records
   the result. Recover the existing commit through the worktree adapter and
   persist it so retries return the same result.

Use the [Rust Onboarding persistence and recovery code](../../../../apps/host/src/projects/onboarding/)
and [Host schema](../../../../apps/host/reylo/schema.sql) as references.
Identify how existing Rust Onboarding rows are read or migrated. Include
the actual compatibility behavior and any cutover prerequisite in the handoff.
