# Brief — `bsqlite` → `sql` + `sql.sqlite` Migration

Copy the verified golden example in [context_capture.blood](../../../../apps/host-blood/src/conversations/context_capture.blood) and [context_capture_tests.blood](../../../../apps/host-blood/src/conversations/__test__/context_capture_tests.blood).

## Shared foundation (`apps/host-blood/src/db/`)

| Artifact | Purpose |
| --- | --- |
| `apps/host-blood/src/db/conn.blood` | `db_open_options()`, `sql_opt_text(Option<str>)`, `sql_error_retryable(sql.Error)`, `sql_error_label(sql.Error)` |
| `apps/host-blood/src/db/migrations.blood` | Spatter-style `NNNN_<name>.sql` loader (`parse_migration_filename`, `load_migrations_dir`, `to_sql_migrations`, `migrate_dir`) |
| `apps/host-blood/migrations/0001_baseline.sql` | Baseline schema copied from `apps/host/reylo/schema.sql` (**do not** call `migrate_dir` automatically on Reylo-managed Host DBs until cutover) |
| `/tmp/blood-v0.0.25/pkg/sql/README.md` | Full `sql` API reference (`sql"..."`, `@derive(sql.Row)`, transactions, error types) |
| `/tmp/blood-v0.0.25/pkg/sql/sqlite/README.md` | `sql.sqlite.Open` options and pooling semantics |
| `/tmp/blood-v0.0.25/pkg/sql/tx.blood` | `sql.Tx` methods (all take a single `sql.Query`) |
| `/tmp/blood-v0.0.25/pkg/sql/db.blood` | Top-level `sql.exec`, `sql.scalar`, `sql.scalar_opt`, `sql.query_as`, `sql.query_opt` (take `(sql_str, params)`) |

## Mechanical conversion rules (keep public `path: str` signatures!)

1. **Open a database** (keeps caller `needs { std.sys.Fs, std.sys.Clock }` unchanged):
   ```blood
   // Before:
   let db = host_blood.missions.integration.open_bsqlite_retry(path, true)?
   defer bsqlite.Database.close(move db)

   // After:
   provide { sql.sqlite.Open(path, host_blood.db.db_open_options()) } {
       ...
   }
   ```
2. **Bound values:**
   - `bsqlite.OwnedVal.text(x)` → `sql.text(x)`
   - `bsqlite.OwnedVal.Int(n)` → `sql.int(n)`
   - `bsqlite.OwnedVal.Null` → `sql.Val.Null`
   - nullable `Option<str>` → `host_blood.db.sql_opt_text(opt)`
3. **Exec & scalar queries:**
   - `db.exec_params(sql_str, params)?` → `sql.exec(sql_str, params)?`
   - `db.exec(script)?` (multi-statement DDL/seed in tests) → `sql.exec_script(script)?`
   - `SELECT 1 FROM ...` existence check → `sql.scalar_opt<i64>(..., [])?` (returns `.None` on 0 rows)
   - `SELECT count(*) FROM ...` → `sql.scalar<i64>(..., [])?`
   - `SELECT last_insert_rowid()` → `sql.sqlite.Sqlite.last_insert_rowid()?`
4. **Row decoding — prefer `@derive(sql.Row)`:**
   ```blood
   @derive(sql.Row)
   priv struct RawTraceState {
       pub closed: i64,
       pub last_seq: i64,
   }

   let .Some(state) = tx.query_opt<RawTraceState>(
       "SELECT o.closed AS closed, coalesce(..., 0) AS last_seq FROM ...",
       [sql.text(op)],
   )? else { return () }
   ```
   Always alias computed expressions with `AS <field_name>` so `@derive(sql.Row)` matches columns by name.
5. **Transactions:**
   - `db.transaction_immediate(|mut tx: bsqlite.Database| -> T { ... })?`
   - → `sql.tx_write(|mut tx: sql.Tx| -> T { ... })?`
   - Inside `sql.tx_write`, `tx.exec`, `tx.query_as<T>`, `tx.query_opt<T>`, `tx.scalar<T>`, `tx.scalar_opt<T>` each take a **single `sql.Query`** built with `sql"..."` interpolation (e.g. `tx.exec(sql"INSERT INTO t(a, b) VALUES($a, $b)")?`).
   - Top-level `sql.exec`, `sql.scalar`, `sql.query_as` take `(sql_str, params)` (or call `.exec()` / `.query_as<T>()` on a `sql"..."` query).
   - Never call `sql.exec` directly on the outer `Db` inside `tx_write`; always use `tx.*`.
   - **Never write `provide { std.sys.Clock.Live }` inside a non-entry function** — Blood rejects it (`service_wiring`). If a function calling `sql.sqlite.Open` lacks `std.sys.Clock`, add `std.sys.Clock` to its `needs` (or leave it on `bsqlite` and note it).
   - Inside `try { ... }`, EVERY `sql.*` call must end with `?` (`sql.query_opt(...)?`, `sql.scalar(...)?`, `sql.exec(...)?`).
6. **Errors:**
   - If a public function has external callers matching specific `bsqlite.Error` variants, keep its signature unchanged and map `sql.Error` cleanly at the boundary; otherwise switch `fails { bsqlite.Error }` → `fails { sql.Error }`.
7. **Worker rules:**
   - Load the `$blood` skill (`.agents/skills/blood/SKILL.md`) first if you need syntax/ownership reminders.
   - Follow the verified golden example directly — don't overthink or spend turns searching the filesystem for stdlib docs; write cleanly and hand back.
   - Edit ONLY the assigned domain's production files.
   - Do NOT edit tests, `package.blood`, `package.lock`, `migrations/`, or `src/db/`.
   - Do NOT run `cargo`/`forge`/`blood` commands; the integration owner runs `blood check --all-errors`, fixes compiler diagnostics, updates tests, and runs verification.
