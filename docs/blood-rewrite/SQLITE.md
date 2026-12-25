# SQLite writer compatibility

Blood 0.0.23's `bsqlite.Database.open_rw` rejects SQLite databases whose
schema contains an UPSERT in a trigger body. In Sakti's schema this
occurs in
[`inherit_worker_permission_mode`](../../apps/host/reylo/schema.sql).
The original Host snapshot passed SQLite's `PRAGMA integrity_check`.
Blood accepted it for reads and rejected it for writes with `Error.Corrupt`.
A checkpointed copy in DELETE journal mode reproduced the failure.

## Minimal reproduction

Create a disposable database using SQLite:

```sql
CREATE TABLE source(id INTEGER PRIMARY KEY);
CREATE TABLE destination(id INTEGER PRIMARY KEY);

CREATE TRIGGER sample AFTER INSERT ON source
BEGIN
    INSERT INTO destination(id) VALUES (NEW.id)
    ON CONFLICT(id) DO NOTHING;
END;
```

Open that file with `bsqlite.Database.open_rw` under Blood 0.0.23.
SQLite reports integrity `ok` and Blood rejects the writer open. An
otherwise identical fixture with the `ON CONFLICT` clause removed opens
successfully. Both the `VALUES` and `SELECT` forms of the UPSERT reproduced
the failure inside the trigger.

## Candidate schema change

On disposable copies of a Rust Host database, replace the trigger's
`ON CONFLICT(build_id) DO NOTHING` with this guard before `BEGIN`:

```sql
WHEN NOT EXISTS (
    SELECT 1 FROM worker_modes WHERE build_id = NEW.build_id
)
```

This expresses the same skip condition for an existing Worker mode. Both
DELETE and WAL copies opened for writing with Blood after the change.
The existing Iroh probe registered a Project, listed it on a new process
invocation, and SQLite's integrity check passed on both copies.

A reduced trigger test also matched the original on SQLite with the
candidate on Blood. Both inserted a new mode, preserved an existing mode,
and rolled back the triggering insert on a mode CHECK violation.

The production schema is still unchanged. Before adopting the guard,
verify it through the full Mission flow and test the Reylo migration
against both engines.
