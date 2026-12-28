---
name: blood-bisect
description: Bisect and isolate slowdowns, hangs, uncached check loops, or cross-package diagnostics in Blood projects without modifying the working tree. Use when blood test hangs or slows down, when blood check passes but blood test fails, when a diagnostic points inside a dependency package, or after a large multi-file rewrite wave introduces a regression.
---

# Bisect an issue in Blood

Isolate the exact commit, directory, file, and expression causing a Blood
failure or slowdown while keeping the working tree intact. Run commands in the
pinned Nix shell and run only one Blood build or test process at a time in a
checkout.

## 1. Triage before bisecting

Check for stuck processes first, never retry on top of an active Blood run, and
never buffer slow commands behind `| tail` (write directly or to a log file).

1. **Inspect running processes** if a command takes longer than expected:
   ```sh
   ps -eo pid,etime,pcpu,pmem,comm,args | grep -E " (blood|clang|cc)" | grep -v grep
   ```
   High CPU/RAM during `blood test --list` means the compiler frontend/checker
   is stuck or looping — not a test runtime deadlock (like SQLite `Busy`).

2. **Shrink to one file, one test, no loops.**
   Never pass multiple directories to `blood test` while diagnosing, and never
   wrap multiple `blood test` calls in a shell `for` loop (you lose output until
   the whole loop finishes). Run one file per command with `time timeout`:
   ```sh
   time timeout 60 nix develop ../.. -c blood test path/to/one_tests.blood --list
   ```
   Use `-k "exact test substring"` if the file has many tests.

3. **Profile the single command with `--self-profile`:**
   ```sh
   time timeout 60 nix develop ../.. -c blood --self-profile test path/to/one_tests.blood --list
   ```
   Read the profile table before guessing:
   - `check` taking ~90%+ with `0/N` cache hits and `store_commit: 0.000 ms`
     means a checker/access failure is **preventing verdict caching**, so every
     selected test re-runs the full check wave from scratch.
   - High `unfinished` counts or growing `solve_depth` indicate a solver
     pressure/inference issue in `instance`, `access`, or `bake`.
   - `blood check` can report `ok: check` (and hit cache in milliseconds) while
     `blood test` (`scope=reaching`) refuses a dependency-package definition.
     Do not assume `blood check` passing clears the test runner.

4. **Confirm whether the failure is global or test-specific:**
   Run `--list` on:
   - the original failing test file,
   - a minimal test that passed on the previous commit, and
   - an unrelated test that does not directly use the suspected feature.
   If even an unrelated test fails with the same diagnostic (for example, inside
   a dependency like `sql:sql.QueryBuilder.val`), a single definition in the
   package is poisoning the shared query wave.

## 2. Bisect in a detached temporary worktree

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
   - If the baseline also fails, move the temp worktree back one commit earlier
     (for example, before the migration/dependency change).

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

## 3. Avoid the phase-masking trap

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

## 4. Narrow inside a coupled module

When files in one directory depend on each other and cannot be reverted
independently:

1. Read the **exact diagnostic** in the dependency or target file — especially
   the `borrows ... here` / `expr` sites and generic/macro boundaries.
2. Grep only the narrowed directory for matching constructs (for example,
   `get_view`, `view_of`, `sql"`, macro interpolations, or `@derive`).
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

## 5. Clean up and verify

1. Apply the minimal verified fix to the real working tree.
2. Remove the temporary worktree:
   ```sh
   git worktree remove --force /tmp/blood-bisect-wt
   ```
3. Run `blood check --all-errors` on the real working tree.
4. Run the affected test files **one file at a time** (starting with the probe
   test and the module owning the fix) and confirm `0 failed, 0 refused` with
   normal timing.
