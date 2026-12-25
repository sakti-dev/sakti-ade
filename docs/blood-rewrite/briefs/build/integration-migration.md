# Build integration migration

Read the [Build wave](README.md) and [worker guidance](../README.md).
Own `apps/host/reylo/schema.sql`, one additive Build migration, its
`reylo.lock` update, and focused cases in `apps/host/tests/host_db_migrations.rs`.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/build/__test__/admission_tests.blood:101` | Use the working `build_admissions` fixture as the DDL source. |
| `apps/host-blood/src/missions/work_slices/slices.blood:19` | Use `SLICES_SQLITE_SCHEMA` for `work_slices`, `work_slice_attempts`, and its index. |
| `apps/host/tests/host_db_migrations.rs:376` | Follow the previous Blood schema migration tests for fresh and upgraded DBs. |
| `docs/development.md:35` | Apply the Reylo workflow on a disposable database. |

The Blood stores and their fixture DDL already exist. The previous
translation report has no migration body. Use those checked fixtures
and existing Rust migration tests as the starter.

1. Add the three tables and index through Reylo after the existing
   Build tables. Consolidate the DDL into one migration. Preserve the
   existing Build, gate, and journal rows on upgrade.
2. Start from the last tracked schema in a disposable DB. Verify upgrade
   and fresh deploy reach the same schema. Cover a terminal Work Slice
   that still retains its attempt ID and the new foreign key references.
3. Run the smallest Forge migration filter and the formatter check.
   Use the pinned Nix shell, at most two build and test jobs, and
   coordinate the single shared verification runner. Report migration
   path, fresh and upgrade results, and any schema mismatch the
   integration owner must resolve.

The owner wires scheduler startup and runs the combined parity suite.
Keep changes within the migration and its tests.
