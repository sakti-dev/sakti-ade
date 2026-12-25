# Storage and recovery

Implement the durable adapters for `host_blood.plan.Store` and
`host_blood.conversations.PlanJournal`. Own
`apps/host-blood/src/plan/sqlite.blood` and
`apps/host-blood/src/plan/__test__/sqlite_tests.blood`. Keep both adapters
on the same database. Coordinate any schema or migration edits with
the integration owner.

## Reference

- [Shared interfaces](../../INTERFACES.md)
- [Rust Plan persistence](../../../../apps/host/src/plan/store.rs)
- [Rust stream history](../../../../apps/host/src/ws/history.rs)
- [Host schema](../../../../apps/host/reylo/schema.sql)
- [SQLite diagnosis and candidate trigger](../../SQLITE.md)

## Deliverable and checks

1. Use disposable SQLite fixtures. Evaluate the candidate trigger change
   on a copied Host database before proposing a production migration.
   Check that it inserts a new Worker mode, preserves an existing one, and
   propagates other constraint failures.
2. Persist submitted and effective selection, Project scope, text, and
   terminal outcome. Make acceptance, text append, and finish atomic with
   the corresponding journal entry. Return transcript and cursor from a
   single snapshot.
3. Verify exact duplicate submissions return the saved turn, a conflicting
   duplicate is rejected, and a different ID cannot create a second
   running turn. Verify append and finish reject stale turns. Reopen after
   committing partial text, recover the unfinished turn as interrupted,
   and verify its journal still replays in order.
4. Report database shape, remaining migration work, and how the integration
   owner can wire both adapters to the same database. Keep the SQLite
   writer investigation separate from Agent Adapter work.
