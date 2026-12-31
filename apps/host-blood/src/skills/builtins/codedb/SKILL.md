---
name: codedb
description: Read before using codedb.* or exploring unfamiliar/external repositories. Covers the exact 6-tool workflow, when to omit vs pass `root`, built-in exclusions, and narrowed bash (rg) fallbacks to avoid wasted calls and invalid_request errors.
---

# CodeDB Search Playbook

Only six CodeDB tools exist in Code Mode:
- `codedb.context({ task, max_tokens?, root? })`
- `codedb.explain({ name, root? })`
- `codedb.callpath({ from, to, from_path?, to_path?, max_hops?, root? })`
- `codedb.symbol({ name, max_results?, body?, root? })`
- `codedb.callers({ name, max_results?, root? })`
- `codedb.outline({ path, compact?, skeleton?, root? })`

Do not call wire-only tools (`codedb.status`, `codedb.list_dir`, `codedb.read`, `codedb.search`).

## Progressive workflow

1. **No file or symbol yet:** call `codedb.context({ task, max_tokens: 2000 })` with one concrete question naming likely identifiers, routes, or error strings.
2. **Known symbol or call chain:**
   - Definition **and** callers in one call: `codedb.explain({ name })`.
   - Shortest chain from `A` to `B`: `codedb.callpath({ from, to })`.
   - Definitions only / callers only: `codedb.symbol` / `codedb.callers`.
   - Outline of one file (not a directory): `codedb.outline({ path })`.
3. **Trust returned snippets:** use the line numbers and snippets from `codedb.explain` / `codedb.callers` directly instead of re-reading the same lines twice. When more context is needed, call `read` with narrow `offset` and `limit`.
4. **Skip `codedb.context` when the exact file and line range are already given:** call `read` directly.

## External reference directories (`root`)

- **Current workspace:** omit `root` (and omit `project` when only one repo is granted). Never pass `root: "."`.
- **External repo / original source** (for porting, parity, borrowing a pattern, or Verify checks): pass `root: "<abs repo root>"` to any `codedb.*` tool.
- Always pass the **absolute repository root**, never a subdirectory like `src/` and never combine `root` with `project`.
- Works read-only on Git repos, Git worktrees, and non-Git directories.
- Built-in exclusions automatically skip `.env*`, `.git*`, `node_modules/`, build/cache dirs, binaries, and symlinks — no need to run extra `codedb.context` queries trying to prove they are absent.
- External `read` (absolute `path`), `ls` (absolute `path`), and read-only `bash` (absolute `cwd`) are also available when granted.

## Fallbacks

- If `codedb.context` returns `indexed: false`, stop calling `codedb.*` and switch straight to `bash` (`rg` narrowed to a directory or piped through `| head -n 40`) plus targeted `read({ offset, limit })`.
- If a language is not indexed into the symbol graph (0 symbol hits), fall back to narrowed `bash` (`rg`) + `read` rather than retrying CodeDB.
