# Spec: CodeDB Integration & Enforcement in Sakti ADE

**Status:** `ready-for-agent`

## Problem Statement

Sakti ADE orchestrates external ACP harnesses (`vibe-acp`, `antigravity`, and future registry harnesses) across **Plan**, **Mission**, and parallel **Work Slice** sessions. Today, these sessions have no built-in code-intelligence index or guardrails:

1. Agents fall back to slow, noisy `rg`, `grep`, and `cat` loops in shell or built-in search tools, burning tokens and context.
2. Each new Mission or Work Slice git worktree has no shared warm index, so parallel Workers either operate blind or redundantly scan the entire repository.
3. Packaged desktop releases do not bundle or manage the `codedb` binary, forcing manual setup on end-user machines.

## Solution

Integrate `codedb` natively into Sakti ADE across four coordinated layers, without introducing `graff` as an extra harness:

1. **Two-Layer `codedb` Provisioning & Bundling:** Bundle a pinned `codedb` binary inside the Electron desktop package for offline first launch, seed and auto-update a managed copy in `~/.sakti/tools/bin/codedb`, and append that directory last on `PATH` so user-installed `codedb` always takes precedence.
2. **Per-Workspace `codedb mcp` Attachment:** Attach `codedb <workspaceCwd> mcp` as a `stdio` MCP server for every Plan, Mission, and Work Slice session whose workspace contains at least 8 code files, giving each worktree a live, file-watching code index.
3. **Hierarchical CoW Index Seeding:** Warm the root project index on project open, await/CoW-clone it from **Main → Mission** on Mission creation, CoW-clone from **Mission → Work Slices** before fanning out parallel Workers, and prune worktree index caches when worktrees are removed.
4. **All-Phase `codedb` Enforcement:** Extend Sakti ADE's `session/request_permission` phase policy to redirect shell search/peek commands (`rg`, `grep`, `ag`, `ack`, `cat`, `head`, `tail`, `sed -n` on indexed source files) and harness built-in `search`/`grep` tools to `codedb` MCP across all phases (including Build and Work Slices), while preserving `codegraff`-style exemptions for edits, heredoc writes, unindexed files, and small whole-file reads.

## User Stories

1. As a Sakti ADE user, I want `codedb` to work out of the box after installing the desktop app, even offline, so that I never have to manually install or configure a code-intelligence binary.
2. As a developer with my own `codedb` binary on `PATH`, I want my local binary to take precedence over Sakti's managed copy, so that my custom or newer build is respected.
3. As a user, I want Sakti ADE to keep its managed `codedb` binary up to date in the background with SHA-256 and executable verification, so that I get fixes automatically without broken binaries.
4. As an agent in a Plan, Mission, or Work Slice session, I want `codedb <workspaceCwd> mcp` attached automatically as an MCP server, so that my index updates incrementally as files change in my worktree.
5. As an agent working in a tiny repository (fewer than 8 code files), I want Sakti ADE to skip attaching `codedb mcp`, so that I don't waste context on an unnecessary tool.
6. As a user starting a Mission right after opening a project, I want Sakti ADE to warm and await the root index before CoW-cloning it to the Mission worktree, so that the Mission does not start cold.
7. As a Leader fanning out parallel Work Slices after Contract Freeze, I want each Worker worktree to receive a CoW-cloned copy of the Mission's index, so that every Worker immediately sees both the root codebase and the frozen contracts without N parallel re-scans.
8. As a user archiving or deleting a Mission or Work Slice worktree, I want its temporary `~/.codedb/projects/<hash>/` cache directory removed, so that stale worktree indexes do not accumulate on disk.
9. As a Sakti ADE maintainer, I want agents in Plan, Specify, Verify, Build, and Work Slice turns to be redirected away from shell `rg`/`grep`/`cat` on indexed source files and built-in `search`/`grep` tools, so that they consistently use `codedb` MCP for code exploration.
10. As an agent writing files via `sed -i` or `cat <<'EOF'`, or reading unindexed files (`.json`, `.md`, `.csv`) or small whole files, I want those commands exempted from the `codedb` redirect guard, so that normal editing and non-code inspection are never blocked.
11. As a user or test runner needing to bypass the guard temporarily, I want an environment opt-out (`SAKTI_NO_CODEDB_GUARD=1`), so that debugging or custom workflows remain unblocked.

## Implementation Decisions

- **Two-Layer Binary Provisioner:** Mirror `harness`'s `codedb_bundle` design in `@sakti-code/server`. Bundle a pinned `codedb` release binary in Electron `extraResources` via a pre-package fetch script. At runtime, seed `~/.sakti/tools/bin/codedb` from the bundled copy when missing or older, run a debounced background updater against `justrach/codedb` `releases/latest` (verifying `checksums.sha256` and running `codedb --version` before atomic rename), and support `SAKTI_CODEDB_AUTO_INSTALL=0`. Append `~/.sakti/tools/bin` **last** on `PATH` in harness launch environments.
- **Per-Workspace `codedb mcp` Server:** Extend `mcpServersFor(workspaceId)` so that when `codedb` is resolved and the workspace has `>= 8` code files (respecting `.gitignore` and skipping data/doc extensions), it adds `{ name: "codedb", type: "stdio", command: codedbPath, args: [workspaceCwd, "mcp"] }` alongside the existing Sakti `/mcp` server. Let `codedb mcp` honor `.codedbrc` natively.
- **Hierarchical CoW Index Seeding:** Compute `codedb`'s project directory key using `Wyhash(seed=0, canonicalCwd)` formatted as 16 lowercase hex chars under `~/.codedb/projects/<hash>/`.
  - On project open, spawn a non-blocking `codedb <projectRoot> status` warm-up.
  - On Mission worktree creation, ensure/await the root index (bounded 15 s timeout) and CoW-clone (`cp --reflink=auto -r` on Linux, `cp -cR` on macOS, recursive copy fallback) into `<hash(missionWorktree)>`, rewriting `project.txt` and removing `cli-daemon.lock`.
  - Before parallel Work Slice fan-out, ensure `<hash(missionWorktree)>` exists once (seeding from root + `codedb status` if needed), then CoW-clone `<hash(missionWorktree)>` → `<hash(workerWorktree)>` for each Worker.
  - Prune `<hash(worktree)>` when a Mission or Work Slice worktree is deleted.
- **All-Phase `codedb` Permission Guard:** Extend `evaluatePhasePermission` so a `codedb` redirect guard runs *before* the `unrestricted` early return (covering Plan, Specify, Verify, Build, and Work Slices when `codedb mcp` is active and `SAKTI_NO_CODEDB_GUARD !== "1"`).
  - Configure ACP harnesses to run in `accept-edits` (non-bypass) mode so `execute` and `search` calls emit `session/request_permission`, with Sakti ADE auto-approving safe commands in `Build`/`Work Slices` once the guard passes.
  - Reject built-in `search`/`grep` tools (`kind === "search"` or search tool names) with a `codedb` MCP redirect.
  - For shell `execute` commands, port `codegraff`'s `codedb_guard_scope` rules: detect `rg`/`grep`/`ag`/`ack`/`cat`/`head`/`tail`/`sed -n` on concrete paths, exempt `sed -i`, heredoc writes, and small whole-file reads, and verify via a cached `codedb outline <path>` (2 s timeout) that the target file is actually indexed before rejecting.
- **Turn Directives:** Update Plan, Specify, Build, and Worker prompt directives to instruct agents to use `codedb` MCP (`context`, `explain`/`around`, `callpath`, `list_dir`, `status`) first.

## Testing Decisions

- Test external behavior at module boundaries rather than internal helper details:
  - **Provisioner:** Unit-test version comparison, checksum verification, `--version` gate rejection of non-runnable binaries, `PATH` ordering (user binary wins over managed), and `SAKTI_CODEDB_AUTO_INSTALL=0` using local fixture files/temp dirs (no live GitHub network calls in CI).
  - **MCP Wiring:** Unit-test `mcpServersFor` with tiny-repo (`< 8` code files) vs. normal-repo (`>= 8` code files) fixtures and missing vs. present `codedb` binary.
  - **CoW Index Seeding:** Integration-test `Wyhash` path derivation, `Main -> Mission -> Worker` index cloning, `project.txt` rewrite, `cli-daemon.lock` removal, bounded wait when root index is missing, and worktree cleanup pruning using temp directories and a stub/mock `codedb` script.
  - **Permission Guard:** Unit-test `evaluatePhasePermission` across `plan`, `specify`, `verify`, and `unrestricted` (Build/Worker) modes against `rg`, `grep`, `cat`, `sed -i`, heredoc writes, unindexed `.md`/`.json` files, built-in `search` tools, `read_file`, and `SAKTI_NO_CODEDB_GUARD=1`.
- Prior art in the codebase: `harness-installer.test.ts`, `mcp-http-server.test.ts`, `branch-integrator.test.ts`, and `plan-whitelist.test.ts` (if present) / `dag-scheduler.e2e.test.ts`.

## Out of Scope

- Adding `graff` (`codegraff`) as an ACP harness in `harness-registry.ts`.
- Integrating the paid `codedb-pro` MCP daemon.
- Parsing `codedb.snapshot` binary internals directly in TypeScript.
- Adding a Desktop Settings UI toggle for `codedb` auto-updates (env opt-out `SAKTI_CODEDB_AUTO_INSTALL=0` and `SAKTI_NO_CODEDB_GUARD=1` are sufficient for v1).

## Further Notes

- Reference implementations inspected in `/tmp/codegraff` (`codedb_guard_scope.zig`, `codedb_health.zig`, `agent_worktree.zig`) and `/tmp/harness` (`codedb_bundle.rs`, `lib.rs`, `docs/adr/0006-harness-installs-codedb-for-agents.md`).
