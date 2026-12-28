# Brief — `bsqlite` → `sql` + `sql.sqlite` Migration

Copy the verified golden example in [context_capture.blood](../../../../apps/host-blood/src/conversations/context_capture.blood) and [context_capture_tests.blood](../../../../apps/host-blood/src/conversations/__test__/context_capture_tests.blood).

> **Mandatory worker startup:** First load `.agents/skills/blood/SKILL.md` (the `$blood` skill). Follow the rules below directly — do **not** overthink or spend turns searching the filesystem for stdlib docs. Start editing your assigned files immediately and hand back when done.

## Shared foundation (`apps/host-blood/src/db/`)

| Artifact | Purpose |
| --- | --- |
| `apps/host-blood/src/db/conn.blood` | `db_open_options()`, `sql_opt_text(Option<str>)`, `sql_error_retryable(sql.Error)`, `sql_error_label(sql.Error)` |
| `apps/host-blood/src/db/migrations.blood` | Spatter-style `NNNN_<name>.sql` loader (`parse_migration_filename`, `load_migrations_dir`, `to_sql_migrations`, `migrate_dir`) |
| `apps/host-blood/migrations/0001_baseline.sql` | Baseline schema copied from `apps/host/reylo/schema.sql` (**do not** call `migrate_dir` automatically on Reylo-managed Host DBs until cutover) |
| `/tmp/blood-v0.0.25/pkg/sql/README.md` | Full `sql` API reference (`sql"..."`, `@derive(sql.Row)`, transactions, error types) |
| `/tmp/blood-v0.0.25/pkg/sql/sqlite/README.md` | `sql.sqlite.Open` options and pooling semantics |
| `/tmp/blood-v0.0.25/pkg/sql/tx.blood` | `sql.Tx` methods (all take a **single** `sql.Query`) |
| `/tmp/blood-v0.0.25/pkg/sql/db.blood` | Top-level `sql.exec`, `sql.scalar`, `sql.scalar_opt`, `sql.query_as`, `sql.query_opt` (take `(sql_str, params)`) |

---

## Critical traps learned from Waves 1–3 (DO NOT REPEAT)

Every item below actually broke `blood check` or `blood test` in Waves 1–3. Follow them strictly on the first pass:

### 1. Never interpolate a `view` value inside `sql"..."` (silent repo-wide breaker)
- **Trap:** Passing a `view str` from `get_view(i)` or `view_of()` into `sql"..."` — **even with `.clone()`** — can poison Blood `0.0.25`'s shared `sql:sql.QueryBuilder.val` access check with `view_escapes`.
  - `blood check --all-errors` still reports `ok: check`!
  - `blood test` fails **every** test in the package (even non-SQL tests) and disables verdict caching (`0/N` hits), turning normal runs into multi-minute hangs.
- **Rule:** Use `get_cloned(i)` or bind an owned `str` local *before* constructing `sql"..."`. Also avoid `sql.frag(...)` inside `sql"..."` — branch on `if` with static SQL strings instead.
  ```blood
  // BAD:
  let .Some(project_id) = project_ids.get_view(index) else { fail .StoreUnavailable }
  tx.exec(sql"INSERT INTO t VALUES(${project_id.clone()})")?

  // GOOD:
  let .Some(project_id) = project_ids.get_cloned(index) else { fail .StoreUnavailable }
  tx.exec(sql"INSERT INTO t VALUES(${project_id.clone()})")?
  ```

### 2. `try { ... } catch` MUST wrap `provide { sql.sqlite.Open(...) }`
- **Trap:** `sql.sqlite.Open(...)` itself raises `sql.Error`. Putting `catch` only on `sql.tx_write(...)` *inside* `provide { ... }` fails with `unhandled_failure: sql.Error`.
- **Rule:** Wrap the entire `provide` block and propagate with `?` inside:
  ```blood
  // GOOD:
  let out = try {
      provide { sql.sqlite.Open(path, host_blood.db.db_open_options()) } {
          sql.tx_write(|mut tx: sql.Tx| -> T {
              ...
          })?
      }
  } catch {
      MyError.Stale => fail .Stale,
      _ => fail .StoreUnavailable,
  }
  ```

### 3. Never write `provide { std.sys.Clock.Live }` in a non-entry function
- Blood rejects `provide { std.sys.Clock.Live }` inside non-`main`/non-`test` functions (`service_wiring`).
- Add `std.sys.Clock` to the function's `needs { ... }` clause instead (and to any layer/caller that calls `provide { Foo.Sqlite(path) }`).
- **Misleading diagnostic:** When a helper calls `provide { Foo.Sqlite(path) }` and lacks `std.sys.Clock`, Blood may tell you to add `needs { Foo }` instead. Add `std.sys.Clock` to the helper (and `std.sys.Clock.Live` to any `test` block missing it).

### 4. Exact `sql.Tx` vs top-level `sql.*` arities
| Context | Call form | Args |
| --- | --- | --- |
| Inside `sql.tx` / `sql.tx_write` | `tx.exec(sql"...")?` | **1** (`sql.Query`) |
| Inside `sql.tx` / `sql.tx_write` | `tx.query_opt<T>(sql"...")?` / `tx.query_as<T>(sql"...")?` | **1** (`sql.Query`) |
| Inside `sql.tx` / `sql.tx_write` | `tx.scalar<T>(sql"...")?` / `tx.scalar_opt<T>(sql"...")?` | **1** (`sql.Query`) |
| Outside tx (directly in `provide`) | `sql.exec(sql_str, [sql.text(x)])?` | **2** (`(str, [Val])`) |
| Outside tx (directly in `provide`) | `sql"...".exec()?` / `sql"...".query_opt<T>()?` | **0** (method on `sql.Query`) |
| Multi-statement DDL / scripts | `sql.exec_script(script)?` | **1** (`str`) |

- Never pass 1 `sql.Query` arg to top-level `sql.exec(...)` or 2 args to `tx.exec(...)`.
- Never call top-level `sql.exec(...)` inside `tx_write`; always use `tx.*`.

### 5. Missing-file guards for read-only / non-creating opens
- `sql.sqlite.Open` creates the SQLite file if absent (read-write).
- Any path that previously expected empty / `.None` / `NotFound` / `StoreUnavailable` on a missing file **must** guard before entering `provide`:
  ```blood
  if !(std.sys.Fs.exists(path) ?? false) { fail .StoreUnavailable }
  ```

### 6. Error matching inside `catch`
- **Do not** write `error => fail helper(error)` when the `try` block can raise more than one error type (e.g., `sql.Error` + `MyError`) — Blood rejects typed binding in multi-error catch-alls.
- Match concrete `sql.Error` **unit variants** explicitly when needed, or fall back to `_ => fail .StoreUnavailable`:
  ```blood
  } catch {
      JournalError.Unavailable => fail .Unavailable,
      sql.Error.UniqueViolation => fail .InvalidRequest,
      sql.Error.ForeignKeyViolation => fail .InvalidRequest,
      sql.Error.Constraint => fail .InvalidRequest,
      _ => fail .Unavailable,
  }
  ```
- Do not include unreachable `MyError.Variant` arms if nothing inside the `try` block can raise that variant.

### 7. Ownership, `Option`, and row-extraction details
- `sql.sqlite.DEFAULT_STMT_CACHE_CAP` (NOT `sql.DEFAULT_STMT_CACHE_CAP`).
- When extracting an owned `sql.Val` from `rows.items.get_view(r).vals.get_view(c)`, call **`val.to_owned()`** (NOT `val.clone()`, which stays `view sql.Val`).
- Annotate `let loaded: Option<T> = try { ... }` (or `let x: Option<T> = match ...`) whenever branches return bare `.None` / `.Some(...)` so Blood can infer `Option<T>`.
- When constructing an owned struct from a borrowed `row` parameter or `rows[0]`, `.clone()` non-`Copy` fields (`moved_read_param` / `view_escapes`).
- Inside `try { ... }`, **every** `sql.*` call and fallible helper must end with `?`.
- Do not unwrap `try f()` once if `f()` already returns `Result<bool, E>` — match both layers.
- Do not put `defer bsqlite.Database.close(move db)` *and* a manual `close(move db)` in the same scope during test edits.

### 8. Row decoding — prefer `@derive(sql.Row)`
```blood
@derive(sql.Row)
priv struct RawTraceState {
    pub closed: i64,
    pub last_seq: i64,
}
```
Always alias computed expressions with `AS <field_name>` (e.g., `coalesce(..., 0) AS last_seq`).

### 9. Bound values
- `bsqlite.OwnedVal.text(x)` → `sql.text(x)`
- `bsqlite.OwnedVal.Int(n)` → `sql.int(n)`
- `bsqlite.OwnedVal.Null` → `sql.Val.Null`
- nullable `Option<str>` → `host_blood.db.sql_opt_text(opt)`

### 10. Lexical `needs { sql.Db }` on layers — NO nested `sql.sqlite.Open`
- **Trap:** `sql.Tx` is only a transaction token (`{ id, dialect }`), not a connection handle. Any service layer whose method runs SQL on a caller's `tx: sql.Tx` (e.g., `ApprovalAuthority.persist_mode`, `AssessmentSubmissionOwner.current`, `AssessmentOwnerPublisher.publish`) must declare `needs { ..., sql.Db }`.
- Blood resolves a layer's `needs { sql.Db }` **lexically at the `provide { Layer }` construction site**, NOT dynamically at the call site inside a callee's `provide { sql.sqlite.Open(path, ...) }`.
- Opening a nested `provide { sql.sqlite.Open(path, ...) }` inside a function that invokes that layer will cause the layer to execute against the *outer* `sql.Db` while the callee holds a write lock on the *inner* `sql.Db` (`SQLITE_BUSY` deadlock / wrong transaction).
- **Rule:**
  1. Add `sql.Db` to the callee's `needs` (e.g., `decide_live_approval`) and drop its inner `provide { sql.sqlite.Open(...) }` so it runs `sql.tx_write(...)` on the ambient `sql.Db`.
  2. Provide `provide { sql.sqlite.Open(path.clone(), host_blood.db.db_open_options()) }` **OUTSIDE** `provide { <Layer> }` at the caller/test boundary so the caller, layer, and callee all share the exact same `sql.Db` connection and `sql.Tx`.
  3. Keep a convenience wrapper (like `decide_approval` using `ReceiptOnlyApprovalAuthority`) owning `provide { sql.sqlite.Open(...) }` only when the layer it provides does **not** touch `sql.Db`.

### 11. Do NOT run multi-test `--list` while `blood check` still fails
- **Trap:** Even **1** remaining error (including an expected cross-lane error outside your assigned files) prevents Blood from caching verdicts (`0/N` hits). Running `blood test <multi-test-file> --list` then repeats the full uncached check wave *once per test* (5–8 tests easily blow past `timeout 90`/`150`).
- **Rule:**
  1. Only run `blood test <assigned-lane-test> --list` **when `blood check --all-errors` returns `ok: check`**.
  2. If the only remaining `blood check` error(s) are outside your assigned files, **skip `--list` and hand off immediately** with the exact error list.
  3. Never keep bumping `timeout` on a hanging `--list` — stop and report the exact `blood check` status.

### 12. Never put `${sql.frag(...)}` inside a plain `"..."` string (silent runtime SQL error)
- **Trap:** Writing `"SELECT ... ${sql.frag(expr)} ..."` (plain `str`, NOT `sql"..."`) compiles cleanly because `${...}` runs regular string interpolation, emitting garbage SQL text (not a SQL fragment) directly to SQLite. Broad `catch { _ => fail .StoreUnavailable }` then masks the syntax error at runtime.
  - Caught in Wave 4 (`approvals.blood::pending_turn_approval`), breaking 2/5 tests in `approvals_tests.blood` even though `blood check --all-errors` printed `ok: check`.
- **Rule:** Avoid `sql.frag(...)` altogether when possible; branch with `if` over complete static SQL strings instead:
  ```blood
  // BAD (plain str interpolation emits invalid SQL):
  let found = sql.query_opt<ApprovalPendingRow>(
      "SELECT ..., ${sql.frag(session_column)} AS flag FROM ...",
      params,
  )?

  // GOOD (static SQL strings):
  let query = if has_tickets {
      "SELECT ..., EXISTS(...) AS flag FROM ..."
  } else {
      "SELECT ..., 0 AS flag FROM ..."
  }
  let found = sql.query_opt<ApprovalPendingRow>(query, params)?
  ```

### 13. Do NOT swallow domain errors or constraint errors inside `sql.tx_write` `catch`
- **Trap:** Wrapping `provide { sql.sqlite.Open(...) } { sql.tx_write(...) }` in a `catch { _ => fail .Unavailable }` silently swallows domain errors raised *inside* the closure (e.g., `JournalError.Stale`, `JournalError.InvalidRequest`) AND SQLite constraint errors (`sql.Error.UniqueViolation`, `ForeignKeyViolation`, `Constraint`).
  - `blood check --all-errors` and `--list` both pass — only executing the focused test catches it.
  - Caught twice in Wave 4: `durable_runs.blood::admit_durable_run` (swallowed `UniqueViolation`) and `journal.blood::admit_child` (swallowed `JournalError.InvalidRequest` and `JournalError.Stale`).
- **Rule:** Re-raise **every** domain error variant that can be raised inside the `try` block, and explicitly map `sql.Error.{UniqueViolation, ForeignKeyViolation, Constraint}` whenever the original function treated constraint failures as `InvalidRequest` (do not add unreachable variants, per Trap 6).
  ```blood
  } catch {
      JournalError.InvalidRequest => fail .InvalidRequest,
      JournalError.Stale => fail .Stale,
      JournalError.Unavailable => fail .Unavailable,
      sql.Error.UniqueViolation => fail .InvalidRequest,
      sql.Error.ForeignKeyViolation => fail .InvalidRequest,
      sql.Error.Constraint => fail .InvalidRequest,
      _ => fail .Unavailable,
  }
  ```

---

## Remaining work inventory (after Wave 4)

Wave 4 is **complete and verified** (`blood check --all-errors` → `ok: check`; 72/72 focused tests passed, 0 failed, 0 refused).

Exact current footprint in `apps/host-blood/`:
- **1 production file** still references `bsqlite.`: `src/missions/integration/results.blood` (`open_delivery` and `open_bsqlite_retry` only — kept temporarily for tests).
- **120 `__test__/*.blood` files** + **1 file in `tests/`** (`121` test files total) still reference `bsqlite.`.

### Wave 5 test migration lane breakdown (zero file overlap)

| Lane | Scope | Files |
| --- | --- | --- |
| **5A — Transport tests** | `src/transport/__test__/*.blood` | 37 |
| **5B — Toolkits + Workers tests** | `src/toolkits/{codemode,subagents,scripts,workspace,worker_observation}/__test__/*.blood`, `src/workers/__test__/*.blood` | 29 |
| **5C — Missions (core) tests** | `src/missions/{specify,approval,verify,integration,work_slices,build}/__test__/*.blood` | 29 |
| **5D — Remaining tests** | `src/missions/{,merge/,lifecycle/,delivery/}__test__/*.blood`, `src/skills/__test__/*.blood`, `src/plan/__test__/*.blood`, `src/projects/{,onboarding/}__test__/*.blood`, `src/agents/__test__/*.blood`, `tests/*.blood` | 26 |

After Lanes 5A–5D pass:
- Check `missions/approval/inventory.blood::inv_managed_lifecycle` — optionally move it onto the same `sql.Tx` (removes the nested WAL reader open inside an active tx).
- Optionally remove temporary `*_sql_tx` forwarding aliases in `missions/merge_assessment_owner.blood` and update the 3 `missions/merge/*.blood` callers.
- Delete `open_delivery` / `open_bsqlite_retry` from `src/missions/integration/results.blood` (if unused after Wave 5).
- Remove the direct `bsqlite` dependency from `apps/host-blood/package.blood`. Add `Grant { via: ["sql.sqlite", "bsqlite"], caps: [.Clock, .Fs, .Stdio] }` to the root package's `grants` before running `blood pkg lock`. The pinned `sql.sqlite` package still uses `bsqlite` and the resolver requires that scoped grant once the direct dependency is gone. The lockfile should keep the existing transitive revision and hash.

### Rules specific to test migrations (Wave 5)
1. **Use `sql.sqlite.Open` + `sql` helpers** inside test helpers (`provide { sql.sqlite.Open(path.clone(), host_blood.db.db_open_options()) } { ... }`). Ensure `std.sys.Clock.Live` is provided in any `test` block (and `std.sys.Clock` in any private helper's `needs`) that opens SQLite.
2. **Never use `get_view` / `view_of` inside `sql"..."`** (Trap 1), **never interpolate `${sql.frag(...)}` inside plain `"..."`** (Trap 12), and **never double-close** (`defer bsqlite.Database.close(move db)` + manual `close`) when refactoring a helper.
3. **Preserve multi-statement DDL** via `sql.exec_script(SCHEMA)?` inside `provide { sql.sqlite.Open(...) }`.
4. **Preserve `fails { ... }` test helper semantics:** if converting a private helper from `fails { bsqlite.Error }` to `fails { sql.Error }` (or returning `Option<T>`/`i64`/`str`), keep the helper behavior identical (e.g., missing-file guard where a test asserts missing DB behavior, `sql.scalar_opt`, `sql.query_as` with `@derive(sql.Row)` or positional `sql.Db.run` helper).
5. **Do not weaken assertions.** If a test asserts a specific SQLite error or constraint violation, assert the matching `sql.Error` variant (e.g., `sql.Error.UniqueViolation`).
6. **Do not edit production files** (`src/**/*.blood` outside `__test__/`) unless specifically assigned. If a test calls `open_delivery` or `open_bsqlite_retry`, switch the test helper to `provide { sql.sqlite.Open(...) }` directly instead of calling those deprecated helpers.
7. **Always check `blood check --all-errors` first** (Trap 11): only run a single-file `--list` probe if `blood check` prints `ok: check`. Never bump `timeout` or run multi-dir batches / `for` loops.

---

## Worker & verification rules (max 2 recommended; up to 4 if user authorizes)

### Workers (in isolated `worktree` checkouts)
- First load `.agents/skills/blood/SKILL.md` (the `$blood` skill).
- Do not overthink or explore unrelated stdlib files — edit immediately using the rules above.
- Edit **only** assigned files (and any directly affected test file **only** when a public/service signature in your lane flips from `bsqlite.Database` to `sql.Tx` — list every test file touched in your handoff). Do **not** edit `package.blood`, `package.lock`, `migrations/`, or `src/db/` unless explicitly assigned.
- **Work with the compiler in your isolated worktree:**
  1. Run `cd apps/host-blood && nix develop ../.. -c blood check --all-errors` and fix diagnostics inside your assigned files until `ok: check`. (Do not fix unrelated lanes.)
  2. **Only if `blood check --all-errors` prints `ok: check`**, run **one** single-file reaching probe with a timeout (add `-k "<one test>"` if the file has many tests; do **not** bump `timeout` if it hangs):
     `cd apps/host-blood && time timeout 90 nix develop ../.. -c blood test <assigned-lane-test> --list`
     Fix any `[access]` / `sql:sql.QueryBuilder.val` / `scope=reaching` errors this reveals (never ignore `view_escapes` in a dependency package).
     If the only remaining `blood check` error(s) are outside your assigned files, **skip `--list` and hand off immediately**.
  3. Do **not** run full runtime test suites, multi-directory `blood test`, `for` loops, `cargo`, or `forge`.
- Hand back a concise list of changed files, exact `blood check` + `--list` results, and any remaining cross-lane blockers.

### Integration owner
- Merge each completed worktree's changes into the main checkout cleanly.
- After all lanes land, run `blood check --all-errors` until `ok: check`.
- Run affected `blood test` files **one file at a time** (never multi-directory batches, never `for` loops that hide output until the end, never buffer slow runs behind `| tail`).
- If `blood check` passes but `blood test` hangs, slows down, or reports an error inside a dependency package (like `sql:sql.QueryBuilder.val`), load `.agents/skills/blood-troubleshoot/SKILL.md` immediately.
- Once all tests pass, rebuild `apps/host-blood/target/libhost_blood.so` (`blood build host_blood --emit cdylib --emit-header target/iroh_abi.h -o target/libhost_blood.so`), run `./target/debug/sakti-iroh-spike apps/host-blood/target/libhost_blood.so`, and run headless Iroh E2E acceptance (`blood-rewrite-e2e` skill).
