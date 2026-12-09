# 04: All-Phase CodeDB Permission Guard & Prompt Directives

**What to build:** Enforce `codedb` usage across Plan, Specify, Verify, Build, and Work Slice sessions by intercepting shell search/peek commands and built-in search tools in `session/request_permission` while preserving editing and non-code exemptions, and reinforce `codedb` MCP in agent directives.

**Blocked by:** 02: Per-Workspace `codedb mcp` Wiring & Tiny-Repo Routing

**Status:** ready-for-agent

- [ ] Add `packages/server/src/codedb/codedb-guard.ts` implementing `evaluateCodedbGuard(...)`, porting `codegraff`'s `codedb_guard_scope` rules: reject shell `rg`/`grep`/`ag`/`ack`/`cat`/`head`/`tail`/`sed -n` on indexed files (verified via cached 2 s `codedb outline <path>`) and built-in `search`/`grep` tools (`kind === "search"` or search tool names), while exempting `sed -i`, heredoc/output writes, pipe-only stdin filters, unindexed files (`.json`/`.md`/`.csv`), small whole-file reads (`<= 64 KiB`), and `read_file`.
- [ ] Wire `evaluateCodedbGuard` at the top of `evaluatePhasePermission` in `packages/server/src/mission/plan-whitelist.ts` (running before the `unrestricted` early return when `codedbActive && process.env.SAKTI_NO_CODEDB_GUARD !== "1"`), and pass `codedbActive` + `cwd` from `packages/server/src/hub/chat-hub.ts`.
- [ ] Ensure ACP harness sessions default to `accept-edits` (non-bypass) mode in `acp-session-setup.ts` / `chat-hub.ts` so `execute` and `search` calls hit `session/request_permission`, where Sakti ADE auto-approves safe Build/Work Slice commands after the `codedb` guard passes.
- [ ] Update Plan, Specify, Build, and Worker prompt directives in `packages/server/src/mission/mission-prompts.ts` and `packages/server/src/orchestration/dag-scheduler.ts` (`buildWorkerPrompt`) to instruct agents to use `codedb` MCP (`context`, `explain`/`around`, `callpath`, `list_dir`, `status`) first.
- [ ] Add unit tests in `packages/server/src/codedb/__tests__/codedb-guard.test.ts` covering all phases (`plan`, `specify`, `verify`, `unrestricted`), `rg`/`grep`/`cat`, `sed -i`, heredoc writes, unindexed files, built-in `search` tools, `read_file`, and `SAKTI_NO_CODEDB_GUARD=1`.
- [ ] `pnpm typecheck` and `pnpm --filter @sakti-code/server test` pass.
