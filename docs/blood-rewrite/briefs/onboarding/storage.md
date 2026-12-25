# Database and startup recovery

Prepare and verify the smallest Reylo migration needed to open a full Host
database for Blood Plan writes. Own the new migration, the associated Reylo
schema and lock changes, and focused migration tests. Coordinate shared
startup wiring with the integration owner.

## Known compatibility issue

Blood 0.0.23 returns `Error.Corrupt` from `bsqlite.Database.open_rw` when the
schema contains an UPSERT in a trigger body. SQLite's integrity check passes.
The trigger in this repo is `inherit_worker_permission_mode`, which ends its
INSERT with `ON CONFLICT(build_id) DO NOTHING`. The already tested candidate
moves the duplicate check to a trigger-level
`WHEN NOT EXISTS (SELECT 1 FROM worker_modes WHERE build_id = NEW.build_id)`.
Project writes succeeded on disposable full-schema copies in both WAL and
DELETE modes. Start from that candidate and its reduced reproducer. [SQLite investigation](../../SQLITE.md)

## Work and acceptance

1. Build a pre-migration fixture using the repository's Reylo test helpers.
   Confirm the original trigger is present and the Blood writer refuses it.
2. Add a forward migration that replaces the trigger and adds
   `plan_turn_selections` and `plan_turn_projects` using the exact DDL in
   `PLAN_SQLITE_SCHEMA`. Follow the existing Reylo lock and schema update
   workflow. Check fresh initialization and upgrading an existing fixture.
3. Exercise the inherited mode through a lifecycle insert. Check the new
   mode, preservation of an existing mode, and rollback when another mode
   constraint fails. Verify repeated startup leaves data and schema stable.
4. Run read/write verification against a disposable upgraded Host copy.
   Accept one Plan turn, save an assistant delta, close and reopen the
   database, and verify the transcript and journal. Recover an unfinished
   turn as interrupted while preserving its partial text. Report the exact
   command that proved the Blood writer opened the full migrated schema.

Use prepared test snapshots and temporary copies throughout. Leave live Host
data and production cutover to the integration owner. Report whether the
full Rust Mission flow was exercised or only its migration fixtures.

References: [Host schema](../../../../apps/host/reylo/schema.sql) ·
[migration tests](../../../../apps/host/tests/host_db_migrations.rs) ·
[Blood Plan store](../../../../apps/host-blood/src/plan/sqlite.blood) ·
[Host data contract](../../../architecture/data.md)
