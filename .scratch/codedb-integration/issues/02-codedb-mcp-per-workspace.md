# 02: Per-Workspace `codedb mcp` Wiring & Tiny-Repo Routing

**What to build:** Automatically attach `codedb <workspaceCwd> mcp` as a `stdio` MCP server for every Plan, Mission, and Work Slice Worker session whose repository has at least 8 code files.

**Blocked by:** 01: CodeDB Binary Provisioner, PATH Composition & Electron Bundling

**Status:** ready-for-agent

- [ ] Add `packages/server/src/codedb/codedb-workspace.ts` with `countWorkspaceCodeFiles(cwd, limit = 8)` (fast bounded BFS skipping `.git`/`node_modules`/`dist`/`out`/`target` and ignoring non-code files like `.md`/`.json`/`.csv`, stopping as soon as `8` code files are found) and `codedbMcpServerFor({ cwd, codedbCommand })`.
- [ ] Extend `mcpServersFor(target)` in `packages/server/src/runtime.ts` and its caller in `packages/server/src/hub/chat-hub.ts` so each workspace session (Plan, Mission, and Work Slice Worker) receives `{ name: "codedb", type: "stdio", command, args: [workspaceCwd, "mcp"] }` alongside Sakti's `/mcp` server when `codedb` is resolved and `countWorkspaceCodeFiles(workspaceCwd) >= 8`.
- [ ] Preserve full backward compatibility for existing `mcpServersFor` callers/tests that omit `workspaceCwd`.
- [ ] Add unit tests in `packages/server/src/codedb/__tests__/codedb-workspace.test.ts` and `packages/server/src/mcp/__tests__/mcp-http-server.test.ts` covering `< 8` vs `>= 8` code files, non-code file exclusion, and missing vs present `codedb` binary.
- [ ] `pnpm typecheck` and `pnpm --filter @sakti-code/server test` pass.
