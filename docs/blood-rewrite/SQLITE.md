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

## Adopted schema change

This guard replaces the trigger's `ON CONFLICT(build_id) DO NOTHING`. It
expresses the same skip condition for an existing Worker mode:

```sql
WHEN NOT EXISTS (
    SELECT 1 FROM worker_modes WHERE build_id = NEW.build_id
)
```

Both DELETE and WAL copies opened for writing with Blood after the change.
The existing Iroh probe registered a Project, listed it on a new process
invocation, and SQLite's integrity check passed on both copies.

A reduced trigger test also matched the original on SQLite with the
candidate on Blood. Both inserted a new mode, preserved an existing mode,
and rolled back the triggering insert on a mode CHECK violation.

The migration `20261225151421_blood_plan_writes.sql` applies the guarded
trigger to an existing Host database and adds the two Blood Plan tables.
`schema.sql` and `reylo.lock` carry the same change, so a fresh Host and a
released Host database converge on one schema.

Verification against a disposable SQLite database:

```sh
# A fresh database and a released one both reach the migrated schema.
cd apps/host
reylo migrate deploy --url sqlite:/tmp/host-fresh.db
reylo migrate status --url sqlite:/tmp/host-fresh.db
```

A temporary Blood package whose only code is `bsqlite.Database.open_rw`
opened the migrated file: exit `0` for a read/write open, exit `3`
(`Error.Corrupt`) for the same file before the migration. Keep the probe
in a temporary package; the Host tests and the parity harness are the
checked-in checks.

The Host migration tests cover the upgrade from the UPSERT trigger, the
fresh schema, both trigger branches, and repeated startup. The Iroh parity
harness runs its Plan scenarios on a Host-migrated copy, including recovery
of an unfinished turn. The full Rust Mission flow was not exercised by this
slice: it keeps its own fixtures, and the combined run stays with the
integration owner.
