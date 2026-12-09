# Comprehensive Implementation Plan: CodeDB Integration & Enforcement

> Reference spec: [codedb-integration-spec.md](/home/eekrain/CODE/sakti-code-new/.scratch/codedb-integration-spec.md)
> Reference implementations: `/tmp/harness/crates/harness/src/codedb_bundle.rs`, `/tmp/codegraff/src/codedb_guard_scope.zig`, `/tmp/codegraff/src/codedb_health.zig`, `/tmp/codegraff/src/agent_worktree.zig`

---

## Architecture & Invariants (Read Before Coding)

1. **No `graff` harness**: We are **not** adding `codegraff` (`graff`) as an ACP harness. Sakti ADE stays the orchestrator for `vibe-acp`, `antigravity`, etc., and enforces `codedb` across all of them.
2. **Never parse `codedb.snapshot`**: Treat `~/.codedb/projects/<hash>/` as opaque files owned by `codedb`, touching only `project.txt` (rewrite to new worktree path) and `cli-daemon.lock` (delete on clone) when CoW-cloning.
3. **`Wyhash` directory key must match `codedb` / `codegraff`**:
   - Key = `Wyhash(seed = 0n, Buffer.from(canonicalCwd))` formatted as 16 lowercase zero-padded hex chars (`hash.toString(16).padStart(16, "0")`).
   - **Critical**: Verify this exact hash against the local `/home/eekrain/.nix-profile/bin/codedb` binary in a test! Run `codedb <tmpDir> status` in a unit/integration test or check `~/.codedb/projects/` to confirm our JS `wyhash(0n, realpathSync(dir))` produces the exact same 16-hex directory name that `codedb` creates.
4. **Never shadow user-installed `codedb`**:
   - Append `~/.sakti/tools/bin` **last** in `PATH` (`composedCodedbPath`), never first.
   - Check `PATH` (user's `codedb`) before falling back to `~/.sakti/tools/bin/codedb`.
5. **Never mutate `process.resourcesPath/bin`**:
   - Bundled binary inside Electron `extraResources` is read-only & code-signed. Always seed/update into `~/.sakti/tools/bin/codedb`.
6. **Guard never breaks editing or non-code files**:
   - `read_file` / file-viewer tools are never blocked by the `codedb` guard.
   - `sed -i`, heredoc writes (`cat > f <<'EOF'`), unindexed files (`.json`, `.md`, `.txt`, `.csv`, etc.), and small whole-file reads are exempted.
   - Only reject shell `cat`/`head`/`tail`/`sed -n`/`rg`/`grep`/`ag`/`ack` when the target file is confirmed indexed via cached `codedb outline <path>` (2 s timeout).

---

## Module & File Map

| Ticket | New / Modified Files | Key Symbols & Responsibilities |
|---|---|---|
| **01** | `packages/server/src/codedb/codedb-bundle.ts` (new)<br>`packages/server/src/codedb/codedb-manifest.json` (new)<br>`packages/server/src/codedb/__tests__/codedb-bundle.test.ts` (new)<br>`packages/server/src/harness/harness-registry.ts`<br>`packages/server/src/runtime.ts`<br>`apps/desktop/scripts/fetch-codedb.mjs` (new)<br>`apps/desktop/electron-builder.yml`<br>`apps/desktop/package.json` | `resolveCodedbBinary()`, `seedManagedCodedb()`, `keepCodedbCurrent()`, `maybeCheckCodedbSoon()`, `composedCodedbPath()`.<br>Wire `keepCodedbCurrent()` on server runtime boot, `maybeCheckCodedbSoon()` on session start, and `composedCodedbPath()` into harness spawn `env.PATH`.<br>Pre-package script + `extraResources` for `bin/codedb`. |
| **02** | `packages/server/src/codedb/codedb-workspace.ts` (new)<br>`packages/server/src/runtime.ts`<br>`packages/server/src/hub/chat-hub.ts`<br>`packages/server/src/mcp/__tests__/mcp-http-server.test.ts` (or new `codedb-workspace.test.ts`) | `countWorkspaceCodeFiles(cwd, limit = 8)`, `codedbMcpServerFor(cwd)` returning `{ name: "codedb", type: "stdio", command, args: [cwd, "mcp"] }`.<br>Wire `workspaceCwd` into `mcpServersFor(workspaceId)` in `chat-hub.ts` & `runtime.ts`. |
| **03** | `packages/server/src/codedb/codedb-index.ts` (new)<br>`packages/server/src/codedb/__tests__/codedb-index.test.ts` (new)<br>`packages/server/src/worktree/worktree-manager.ts`<br>`packages/server/src/orchestration/branch-integrator.ts`<br>`packages/server/src/orchestration/dag-scheduler.ts`<br>`packages/server/src/hub/chat-hub.ts` | `codedbProjectHash(cwd)`, `warmCodedbIndex(cwd)`, `ensureCodedbIndex(cwd, timeoutMs = 15_000)`, `cloneCodedbIndex(fromCwd, toCwd)`, `pruneCodedbIndex(cwd)`.<br>Project open -> `warmCodedbIndex` (non-blocking).<br>Mission create (`createMissionWorktree` / `chat-hub.ts`) -> `ensureCodedbIndex(projectRoot)` + `cloneCodedbIndex(projectRoot, missionWorktree)`.<br>Worker fan-out (`dag-scheduler.ts` / `allocateWorkerWorktree`) -> `ensureCodedbIndex(missionWorktree)` once + `cloneCodedbIndex(missionWorktree, workerWorktree)`.<br>Worktree delete -> `pruneCodedbIndex(worktreePath)`. |
| **04** | `packages/server/src/codedb/codedb-guard.ts` (new)<br>`packages/server/src/codedb/__tests__/codedb-guard.test.ts` (new)<br>`packages/server/src/mission/plan-whitelist.ts`<br>`packages/server/src/hub/chat-hub.ts`<br>`packages/server/src/harness/acp-session-setup.ts`<br>`packages/server/src/mission/mission-prompts.ts`<br>`packages/server/src/orchestration/dag-scheduler.ts` | `evaluateCodedbGuard({ cwd, codedbActive, toolKind, toolName, commandText, rawInput })`.<br>Called at top of `evaluatePhasePermission` (before `unrestricted` early return) when `codedbActive && process.env.SAKTI_NO_CODEDB_GUARD !== "1"`.<br>Default ACP harness `mode` to `accept-edits` so `execute`/`search` hit `session/request_permission`.<br>Add `codedb` MCP usage directives to `mission-prompts.ts` and `buildWorkerPrompt`. |

---

## Detailed Design Notes per Ticket

### Ticket 01: Provisioner & Packaging
- **Platform asset mapping**:
  - `darwin` + `arm64` -> `codedb-darwin-arm64`
  - `darwin` + `x64` -> `codedb-darwin-x86_64`
  - `linux` + `arm64` -> `codedb-linux-arm64`
  - `linux` + `x64` -> `codedb-linux-x86_64`
  - `win32` + `x64` -> `codedb-windows-x86_64.exe`
- **Managed dir**: `path.join(os.homedir(), ".sakti", "tools", "bin")` (configurable via dependency injection for tests).
- **Atomic install**: Download binary + `checksums.sha256` from GitHub release -> verify SHA-256 -> write to `.codedb.<uuid>.tmp` -> `chmod 0o755` -> `execFileSync(tmpPath, ["--version"], { timeout: 5000 })` -> `fs.renameSync(tmpPath, targetPath)`. Clean up `.tmp` on any failure.
- **Rate limiting**: Single `installLock` promise queue, `30_000` ms initial delay, `3_600_000` ms (1 hr) interval, `600_000` ms (10 min) debounce on `maybeCheckCodedbSoon()`.
- **Opt-out**: `process.env.SAKTI_CODEDB_AUTO_INSTALL === "0"` disables all network/seeding.

### Ticket 02: Per-Workspace `codedb mcp` Wiring
- **Code file detection (`countWorkspaceCodeFiles`)**:
  - Fast bounded BFS (skip `.git`, `node_modules`, `dist`, `out`, `target`, `.next`, `.turbo`, hidden dirs except `.agents`).
  - Stop immediately once `count >= 8` (never walk a 50k-file repo just to count!).
  - Count common source extensions (`.ts`, `.tsx`, `.js`, `.jsx`, `.mjs`, `.cjs`, `.py`, `.rs`, `.go`, `.zig`, `.java`, `.kt`, `.c`, `.cpp`, `.h`, `.hpp`, `.cs`, `.rb`, `.php`, `.swift`, `.scala`, `.vue`, `.svelte`, `.sql`, `.sh`). Ignore `.md`, `.json`, `.yaml`, `.yml`, `.toml`, `.csv`, `.txt`, `.lock`.
- **`mcpServersFor` signature**: Currently `mcpServersFor(target: McpServerTarget)` in `runtime.ts` receives `workspaceId`. Extend `McpServerTarget` with optional `workspaceCwd?: string` and `codedbCommand?: string | undefined` (resolved via `resolveCodedbBinary()`). Keep existing `mcpServersFor` callers backward-compatible!

### Ticket 03: Hierarchical CoW Index Seeding
- **Wyhash**: Implement pure-TS 64-bit `wyhash(seed: bigint, data: Uint8Array): bigint` (standard Wyhash v4 / Zig `std.hash.Wyhash` — verify against actual `codedb` binary on disk in `codedb-index.test.ts` if `codedb` is present, plus deterministic known-vector unit tests!).
- **CoW clone**:
  - Linux: `cp --reflink=auto -r <src> <dst>`
  - macOS: `cp -cR <src> <dst>` (fallback to `cp -R` if filesystem doesn't support `clonefile`)
  - Windows / fallback: `fs.cpSync(src, dst, { recursive: true })`
- **Post-clone fixup**:
  - Delete `path.join(dst, "cli-daemon.lock")` if present (`rmSync(..., { force: true })`).
  - Write `realpathSync(targetCwd)` to `path.join(dst, "project.txt")`.
- **Single-flight deduplication**: Keep an in-memory `Map<string, Promise<boolean>>` keyed by `canonicalCwd` so concurrent calls to `ensureCodedbIndex(cwd)` share one `codedb <cwd> status` process.

### Ticket 04: `codedb` Permission Guard & Directives
- **Shell command parsing (`codedb-guard.ts`)**:
  - Strip leading env assignments (`FOO=bar `) and split pipeline/chain segments (`|`, `&&`, `||`, `;`) while respecting quotes.
  - Detect search verbs (`rg`, `ripgrep`, `grep`, `egrep`, `fgrep`, `ag`, `ack`) and peek verbs (`cat`, `head`, `tail`, `sed` with `-n` / without `-i`).
  - **Exemptions** (porting `codedb_guard_scope.zig`):
    1. `sed -i` (in-place edit).
    2. Output redirection / heredoc writes (`cat > file`, `cat <<'EOF'`).
    3. Commands with no concrete file/dir path that only read stdin in a pipe (e.g. `some_cmd | grep foo`).
    4. Small whole-file `cat <file>` with no pipes/flags when file size `<= 65_536` bytes.
    5. Any target path that is **not** indexed by `codedb` (checked via `codedb outline <path>` with 2 s timeout, cached in-memory per `${canonicalCwd}\0${targetPath}` for the session/process).
- **Built-in search tool blocking**:
  - If `kind === "search"` or `toolName` is in `{"grep", "grep_search", "ripgrep", "find_by_name", "search_files", "codebase_search"}` (while **allowing** `read_file`, `view_file`, `read`), reject with a clear redirect message to `codedb` MCP (`context`, `explain`/`around`, `callpath`, `list_dir`, `outline`).

---

## Verification Checklist (Must Pass Before Merging Each Ticket)

```bash
pnpm typecheck
pnpm --filter @sakti-code/server test
pnpm --filter @sakti-code/desktop test
pnpm build
```
