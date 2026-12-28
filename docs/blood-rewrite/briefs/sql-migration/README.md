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

---

## Remaining work inventory (after `b49b3d19`)

Exact current footprint in `apps/host-blood/`:
- **40 production files** still reference `bsqlite.` (all blocked on the shared `mut db/tx: bsqlite.Database` seams below).
- **120 `__test__/*.blood` files** + **1 file in `tests/`** still reference `bsqlite.`.

### Do NOT half-flip shared seams
In Wave 3, keeping `merge_assessment_owner.blood` on `bsqlite.Database` while migrating its callers forced temporary `*_sql_tx` duplicates. For the final wave:
1. **Flip the shared interface / owner first** in a single cohesive pass (before fanning out callers), or assign the entire seam (interface + all implementors + callers) to one worker.
2. Delete any temporary `*_sql_tx` duplicates once all callers pass `sql.Tx` (e.g., in `missions/merge_assessment_owner.blood`).

### Wave 4 lane breakdown (zero file overlap, max 4 concurrent workers)

| Lane | Seam / scope | Files |
| --- | --- | --- |
| **4A — Approval seam** | Flip `ApprovalAuthority.persist_mode` from `mut tx: bsqlite.Database` → `tx: sql.Tx` | `toolkits/codemode/approval_admission.blood`, `toolkits/codemode/approvals.blood`, `projects/onboarding/workspace_tools.blood`, `missions/specify/{draft_approval,leader_approval}.blood`, `transport/codemode_approval_wire.blood` |
| **4B — Assessment owner seam** | Flip `AssessmentSubmissionOwner.current` & `AssessmentOwnerPublisher.publish` (plus `worker_assessment_*` / `merge_assessment_*`) → `sql.Tx`, and drop temporary `*_sql_tx` duplicates | `workers/assessment_owner.blood`, `missions/merge_assessment_owner.blood`, `toolkits/codemode/{assessment_submission,assessment_attempts,assessment_settlement,assessment_recovery,assessment_acp}.blood`, `transport/{workspace_recovery_roles,assessment_reservation}.blood` |
| **4C — Overflow & Codemode/Subagents seam** | Flip `stage_overflow`, `apply_conversation_store_delta`, `settle_durable_run`, `current_attempt`, `mission_observe_in_tx` → `sql.Tx` | `toolkits/codemode/{artifact_publish,conversation_store,durable_runs,durable_runtime}.blood`, `toolkits/subagents/journal.blood`, `toolkits/worker_observation/observe.blood`, `plan/{mission_observation,sqlite}.blood`, `transport/{role_web_fetch_runtime,worker_overflow}.blood` |
| **4D — Remaining Missions/Skills/Onboarding/Recovery seams** | Flip `publish_workflow_in`, `save_confirmation`, `effective_mode_in_db`, `completed_attempt_in_db`, `check_snapshot_digest_in_db`, `BuildRetries.Sqlite`, `verify/commands`, `lifecycle/{handoff,lifecycle}`, `open_delivery` / `open_bsqlite_retry`, `workspace_recovery_wire` | `skills/workflow.blood`, `projects/onboarding/sqlite.blood`, `missions/approval/{explore_reports,permission_preference}.blood`, `missions/build/{preview,sqlite}.blood`, `missions/delivery/{permissions,reviews}.blood`, `missions/integration/results.blood`, `missions/lifecycle/{handoff,lifecycle}.blood`, `missions/verify/commands.blood`, `missions/work_slices/{leader_adjustment,multi_scheduler}.blood`, `transport/workspace_recovery_wire.blood` |

After Lanes 4A–4D pass:
- Check `missions/approval/inventory.blood::inv_managed_lifecycle` — move it onto the same `sql.Tx` once `missions/lifecycle/lifecycle.blood` flips (removes the nested WAL reader open inside an active tx).
- **Wave 5 (tests):** Migrate the 120 `__test__/*.blood` files + 1 `tests/` file off `bsqlite.` (or add a tiny shared `sql` test helper module under `src/db/` first so test conversion is a mechanical 1-liner).
- Remove `bsqlite` from `apps/host-blood/package.blood` and re-run `blood pkg lock` (note: `sql.sqlite` retains `bsqlite` as a transitive locked dep).

---

## Worker & verification rules (Option B-light: max 2 concurrent `worktree` workers)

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
