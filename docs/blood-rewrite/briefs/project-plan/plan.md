# Plan and conversation journal

Implement the first Plan turn coordinator and connect the existing
conversation subscription logic to the read interface in
`host_blood.conversations.PlanJournal`. Own
`apps/host-blood/src/plan/turns.blood`,
`apps/host-blood/src/plan/__test__/turns_tests.blood`, and
`apps/host-blood/src/conversations/feed.blood` with its focused tests.
Leave top-level routing and FFI wiring to the integration owner.

## Reference

- [Shared interfaces](../../INTERFACES.md)
- [Rust Plan behavior](../../../../apps/host/src/plan/mod.rs)
- [Plan route contract](../../../architecture/protocol.md#global-plan)
- [Rust stream replay tests](../../../../apps/host/tests/host_ws.rs)

## Deliverable and checks

1. Develop against an in-memory Store and deterministic Agent Adapter
   test layers. Validate and normalize input, check existing request IDs
   before current availability, and resolve the configured selection
   before accepting a new turn.
2. Launch an adapter only for a newly committed acceptance. Save each
   text delta before readers can observe it. Commit the terminal outcome,
   retain partial text on failure, and clean up the run on every exit.
   Coordinate the long-running execution entry point with integration
   so a client disconnect does not cancel an accepted turn.
3. Read committed journal entries through the new seam. Verify resume
   from the last applied cursor and resync when the cursor is ahead or
   the needed history is unavailable. Keep existing fixture subscription
   behavior usable until the durable adapter is wired.
4. Verify duplicate and conflicting submissions, in-progress rejection,
   success, partial failure, and replay. Use exact observable status and
   payload comparisons. Leave scoped repository evidence and native
   provider resumption for later slices.
