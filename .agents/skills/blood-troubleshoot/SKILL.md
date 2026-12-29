---
name: blood-troubleshoot
description: Troubleshoot and bisect Blood language issues, slowdowns, hangs, uncached check loops, effect/layer wiring errors, pkg/sql traps, and cross-package diagnostics. Use whenever blood check, blood test, or blood build hangs, runs slowly, fails unexpectedly, reports missing_provider or view_escapes inside a dependency, or behaves differently across commits or waves.
---

# Troubleshoot and bisect Blood issues

Diagnose and isolate Blood compiler, caching, effect/layer, `pkg/sql`, and test
issues without disturbing the working tree. Run commands in the pinned Nix
shell and run only one Blood build or test process at a time per checkout.

## 1. Triage before bisecting

Check for stuck processes first, never retry on top of an active Blood run, and
never buffer slow commands behind `| tail` (stream directly or write to a log).

1. **Inspect running processes** if a command stalls:
   ```sh
   ps -eo pid,etime,pcpu,pmem,comm,args | grep -E " (blood|clang|cc)" | grep -v grep
   ```
   High CPU/RAM during `blood test --list` means the compiler frontend/checker
   is running — not a test runtime deadlock (like SQLite `Busy`).

2. **Always run `blood check --all-errors` first — never bump timeouts on `--list`:**
   - Even **1** failing definition (including a cross-lane error outside your
     assigned files) prevents Blood from caching verdicts (`0/N` hits,
     `store_commit: 0.000 ms`).
   - Running `blood test <multi-test-file> --list` while `blood check` fails
     repeats the full uncached check wave *once per test* (5–8 tests easily blow
     past `timeout 90`/`150`).
   - Only run `blood test <one-file> --list` after `blood check --all-errors`
     prints `ok: check` (or filter with `-k "<one test>"` / pick a 1-test file).
   - Never pass multiple directories to `blood test` while diagnosing, and
     never wrap `blood test` calls in a shell `for` loop (output stays hidden
     until the entire loop finishes).

3. **Profile a single failing/slow command with `--self-profile`:**
   ```sh
   time timeout 60 nix develop ../.. -c blood --self-profile test path/to/one_tests.blood --list
   ```
   Read the profile table before guessing:
   - `check` at ~90%+ with `0/N` hits and `store_commit: 0.000 ms` means a
     failure is disabling caching and repeating check waves per test.
   - High `unfinished` counts or growing `solve_depth` indicate solver
     pressure/inference issues in `instance`, `access`, or `bake`.
   - `blood check` can report `ok: check` (and hit cache in milliseconds) while
     `blood test` (`scope=reaching`) refuses a dependency-package definition.
     Do not assume `blood check` passing clears the test runner.

4. **Check if the failure is global or test-specific:**
   Run `--list` on:
   - the original failing test file,
   - a minimal test that passed on the previous commit, and
   - an unrelated test that does not use the suspected feature.
   If even an unrelated test fails with the same diagnostic (for example, inside
   `sql:sql.QueryBuilder.val`), a single definition in the package is poisoning
   the shared query wave.

## 2. Known Blood `0.0.25` & `pkg/sql` traps (check these first!)

| Symptom | Root cause | Fix |
| --- | --- | --- |
| `blood check` says `ok: check`, but `blood test` hangs or fails with `view_escapes` in `sql:sql.QueryBuilder.val` (`query.blood:168:5`) even on non-SQL tests | A `view str` (`get_view(i)` / `view_of()`) — even with `.clone()` — or `sql.frag(...)` passed into `sql"..."` poisoned the shared generic access check and disabled verdict caching | Switch `get_view` → `get_cloned` (or bind an owned `str` local) before `sql"..."`; replace `sql.frag` with `if` branches using static SQL strings |
| `missing_provider: layer Foo needs sql.Db` or `SQLITE_BUSY` / wrong-transaction writes | Blood resolves a layer's `needs { sql.Db }` **lexically at the `provide { Layer }` site**, not dynamically inside a callee's `provide { sql.sqlite.Open(...) }` | Add `sql.Db` to the callee's `needs`, remove its nested `provide { sql.sqlite.Open(...) }`, and wrap `provide { sql.sqlite.Open(path.clone(), ...) }` **outside** `provide { <Layer> }` so caller, layer, and callee share one `sql.Db` / `sql.Tx` |
| `unhandled_failure: sql.Error` even though `sql.tx_write(...)` has `catch` | `sql.sqlite.Open(...)` itself raises `sql.Error` | Wrap `try { provide { sql.sqlite.Open(...) } { ... } } catch { ... }` around the whole `provide` block |
| `service_wiring` asking for `needs { Foo }` on a helper calling `provide { Foo.Sqlite(path) }` | Misleading diagnostic when the layer needs `std.sys.Clock` and the helper lacks it | Add `std.sys.Clock` to the helper's `needs` (or `std.sys.Clock.Live` inside a `test` block). Never write `provide { std.sys.Clock.Live }` in a non-entry function |
| `argument_arity_mismatch` on `sql.exec` / `tx.exec` | `sql.Tx` methods take **1** `sql.Query` (`tx.exec(sql"...")`); top-level `sql.exec` takes **2** args `(sql_str, params)` (or call `sql"...".exec()`) | Match the exact arity; never call top-level `sql.exec` inside `tx_write` |
| `type_mismatch` on catch-all `err => fail map(err)` | Multi-error `try` blocks forbid typed binding in catch-all arms | Match concrete `sql.Error` unit variants (`UniqueViolation`, `ForeignKeyViolation`, `Constraint`) or use `_ => fail .StoreUnavailable` |
| `expected sql.Val, found view sql.Val` | `.clone()` on a `view sql.Val` stays a view | Call `.to_owned()` instead |
| `unsupported_type` on `.None` / `.Some(...)` or `moved_read_param` on `row.field` | Missing expected type on `try`/`match`, or moving non-`Copy` field out of borrowed param | Annotate `let x: Option<T> = try { ... }` and `.clone()` non-`Copy` fields |
| Missing DB suddenly creates an empty file | `sql.sqlite.Open` creates the file if absent | Guard read-only/non-creating paths with `if !(std.sys.Fs.exists(path) ?? false)` before `provide` |
| Runtime SQL error masked as `StoreUnavailable` even though `blood check` passed | `${sql.frag(expr)}` was interpolated inside a plain `"..."` string (not `sql"..."`), emitting literal non-SQL text to SQLite | Branch with `if` over complete static SQL strings instead of interpolating `sql.frag` |
| Focused test fails returning `.Unavailable` instead of `.InvalidRequest` / `.Stale` | `try { provide { sql.sqlite.Open } { sql.tx_write(...) } } catch { _ => fail .Unavailable }` swallowed domain errors or `sql.Error.{UniqueViolation, ForeignKeyViolation, Constraint}` | Explicitly re-raise every reachable domain error variant and map `sql.Error.{UniqueViolation, ForeignKeyViolation, Constraint}` in the `catch` block |
| Multi-test `--list` times out at 90s/150s with ~300% CPU and zero output | Usually 1 uncached `blood check` failure (or `sql.QueryBuilder.val`) repeating per test in the file | Run `blood check --all-errors` first; fix any error (or skip `--list` if the only error is cross-lane); probe with `-k "<one test>"` if needed |
| `blood check`, `blood load`, `blood show`, and `blood test` all succeed, but `blood build` fails with `[load] rejected unbound_name` for every item in one new file | Blood `0.0.25` treats `*_spec.blood` filenames (e.g. `provider_spec.blood`) as test/spec files and excludes them from production `blood build`, even though `check`/`test`/`load` include them | Avoid the `*_spec.blood` suffix for production modules (e.g. rename to `*_registry.blood` or `*_contract.blood`) and always verify `blood build` when adding new files |

## 3. Bisect in a detached temporary worktree

Never `git stash`, revert, or hack the main working tree while bisecting.
Create a detached worktree at the last known good commit:

```sh
git worktree add --detach /tmp/blood-bisect-wt <good-commit>
```

1. **Verify the baseline first:**
   Run the single-file probe (`--list`) in `/tmp/blood-bisect-wt`.
   - Apply only the minimal missing wiring fix (such as a `needs` capability
     fix) inside the temp worktree if needed to reach the same compiler phase.
   - Once it passes, run `--self-profile test ... --list` a **second time** to
     confirm warm caching drops to milliseconds.
   - If the baseline also fails, move the temp worktree back one commit earlier.

2. **Bisect by top-level directory first, then subdirectory:**
   Copy one cohesive group at a time from the real working tree into the temp
   worktree using `rsync -a` and re-run the single-file probe:
   ```sh
   rsync -a /path/to/repo/src/<dir>/ /tmp/blood-bisect-wt/src/<dir>/
   ```
   When a group triggers the refusal:
   - If you copied multiple groups together, revert half with
     `git checkout -- src/<dir>` and re-run.
   - Keep bisecting down to the smallest folder or file set that compiles
     cleanly enough to reach the failing phase.

3. **Run the probe one step at a time.**
   Each probe uses one command and `time timeout 60` so results arrive as soon
   as that step finishes.

## 4. Avoid the phase-masking trap

> **Critical:** A different error during bisect is **not** a clean result.

Blood runs phases roughly in order: `load` → `check` → `access`.
If reverting a file causes the probe to stop earlier with:
- `[load] rejected unbound_name`
- `[check] rejected convention_mismatch`
- `[check] rejected argument_arity_mismatch`
- `[check] rejected service_wiring`

then `[access]` **never ran**, so the test is **inconclusive**. Restore the
coupled file(s) so the compiler reaches the target phase before drawing a
conclusion.

Only two outcomes count as real bisect verdicts:
- **Clean pass:** `ok listed=... refused=0`
- **Reproduced target failure:** the exact same diagnostic/phase you are chasing

## 5. Narrow inside a coupled module

When files in one directory depend on each other and cannot be reverted
independently:

1. Read the **exact diagnostic** in the dependency or target file — especially
   the `borrows ... here` / `expr` sites and generic/macro boundaries.
2. Grep only the narrowed directory for matching constructs (`get_view`,
   `view_of`, `sql"`, `sql.frag`, or `@derive`).
3. Test the smallest candidate source change inside `/tmp/blood-bisect-wt`
   first.
4. Once it passes in the temp worktree, verify the change solves the **entire**
   working tree.

### Worked example (Blood `0.0.25` + `pkg/sql`)

- Symptom: `blood check --all-errors` returned `ok: check`, but `blood test`
  over 5 directories hung at ~290% CPU for 11+ minutes; single-file `--list`
  failed in 16–33s with:
  `[access] rejected view_escapes ... (sql:sql.QueryBuilder.val)` at `query.blood:168:5`
  even for unrelated non-SQL tests.
- Cause: `project_ids.get_view(index)` / `project_json.get_view(index)`
  (`view str`) passed into `sql"..."` via `.clone()` poisoned the shared
  `sql.QueryBuilder.val` access check, disabling verdict caching (`0/5` hits,
  `store_commit: 0.000 ms`).
- Fix: switching those two calls to `get_cloned(index)` restored
  `ok listed=1 refused=0` across the entire repo immediately.

## 6. Clean up and verify

1. Apply the minimal verified fix to the real working tree.
2. Remove the temporary worktree:
   ```sh
   git worktree remove --force /tmp/blood-bisect-wt
   ```
3. Run `blood check --all-errors` on the real working tree until `ok: check`.
4. Run the affected test files **one file at a time** (starting with the probe
   test and the module owning the fix) and confirm `0 failed, 0 refused` with
   normal timing.
