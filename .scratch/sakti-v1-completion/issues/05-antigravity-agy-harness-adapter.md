---
id: 05-antigravity-agy-harness-adapter
label: wayfinder:grilling
status: closed
blocked_by:
  - 01-antigravity-acp-dialect-research
  - 02-projects-worktrees-and-plan-mcp
  - 03-live-turn-control-and-acp-config
---

# Antigravity (`agy`) Adapter & Multi-Harness Switching

## Question

Informed by [Antigravity (`agy acp`) Dialect, Auth, & Capabilities](01-antigravity-acp-dialect-research.md), [Projects, Git Worktrees, and Plan MCP Delegation](02-projects-worktrees-and-plan-mcp.md), and [Live Turn Controls, ACP Config Options, and Resume All](03-live-turn-control-and-acp-config.md): how should `@sakti-code/server` model per-harness `AcpDialect` + `launchSpec` so **Antigravity (`agy`)** runs alongside `vibe-acp`, how does per-**Workspace** **Harness** selection (including **Plan** overriding Harness per **Mission**) and mid-Mission Harness switching work with ADR 0001 SQLite handoff, and how is `@sakti-code/server`'s `/mcp` server delivered cleanly to `agy`?

## Resolution

### 1. Unified ACP Engine via `HarnessRegistry` & `AcpDialect`

- Replace static `harnessScriptPath` and single-harness `vibe-acp-adapter.ts` assumptions with ONE shared ACP transport/session engine (`acp-client.ts`, `acp-session-setup.ts`, `chat-hub.ts`) parameterized by:
  - **`HarnessRegistry`**: Built-in entries for `vibe-acp`, `antigravity` (`agy acp --disable-telemetry`), and test mock override. Supports candidate binary discovery (avoiding broken PATH entries vs `~/.local/bin` / minimal Electron GUI `PATH`), optional per-harness binary override in Settings (`settings.harnesses.<id>.binaryPath`), and an `initialize` preflight probe for availability checks.
  - **`AcpDialect`**: Composable per-harness protocol hooks covering `resumePreference` (`"load"` for `vibe-acp`, `"resume"` for `agy`), standing instructions (`_meta.antigravity.systemPrompt.append` vs first-turn prefix), `promptSteers`, `compactionUsageIsStale`, `clientCapabilities`, `normalizeToolUpdate` (mapping Antigravity's `CommandLine`/`Cwd`/`combinedOutput`/`exitCode`), `sessionLost` / poisoned-session patterns (`Session not found`, `Failed to rebuild agent`, `MODEL_PLACEHOLDER_*`, `Corrupted thought signature`), and `_meta["agy.security.warning"]` extraction.

### 2. Antigravity Auth & Environment Sanitization (v1)

- Run `antigravity` on the user's host `~/.gemini` login (`oauth-personal`) in v1 while scrubbing inherited Crashpad pipe variables plus unconfigured `GEMINI_API_KEY`, `GOOGLE_*`, and `AGY_ACP_*` variables (`scrubAntigravityAcpEnvironment`) so host keyring/login state is never silently shadowed.
- Expose an availability/auth status check under **Settings → Harnesses** and map `-32000 Authentication required` prompt errors into an actionable `"Sign in with agy --login"` banner/action (multi-account `--gemini-dir` isolation deferred beyond v1).

### 3. Direct HTTP `/mcp`, Orca Permission Parity, & `elicitation`

- **Direct HTTP `/mcp`**: Verified live that `agy acp 1.5.22` connects directly to HTTP `mcpServers` (`server/discover` → `-32601` → `initialize` → `tools/list`) with custom auth/workspace headers even though `mcpCapabilities` is omitted from `initialize`. Deliver `@sakti-code/server`'s `/mcp` directly over HTTP to both harnesses with no stdio bridge.
- **Conditional `--dangerously-skip-permissions` + Dynamic Enforcement**: Because `agy` exposes `default` / `accept-edits` / `auto` / `plan` (and no `full-access` mode) in `configOptions`:
  - Launch `agy acp --disable-telemetry --dangerously-skip-permissions` **only** when the workspace starts in `full_access`; launch without the flag for `ask` / `accept_edits` (plus optional `auto`).
  - Escalating up to `full_access` mid-session auto-approves incoming `session/request_permission` frames (`fullAccessAnswersRequests`, never auto-approving `interaction_` prompts) without restart; downgrading away from a `--dangerously-skip-permissions`-launched process transparently restarts `agy` and restores via `session/resume`.
- **Questionnaires**: Advertise `clientCapabilities: { elicitation: { form: {} } }` for `agy` so `ask_question` forms (and `interaction_` permission fallbacks) render inline, and surface `_meta["agy.security.warning"]` on risky approvals.

### 4. Multi-Harness Selection, `Plan` Override, & Mid-Workspace Switching

- Store global default **Harness** in Settings; display a compact **Harness** chip beside **Model** / **Thinking** in the composer persisted in `workspaces.harness_id`.
- **Plan** `/mcp` `create_mission({ name, goal, harnessId? })` may assign a target **Harness** explicitly for delegated Missions (`adversarial review` defaults to the Mission's harness until role profiles exist).
- Mid-workspace harness switching (while idle) tears down only that workspace's subprocess, keeps historical SQLite `turns`/`blocks` (each retaining its original `harness_id`/`harness_session_id`), sets `workspaces.harness_id` + clears `workspaces.harness_session_id = null`, inserts a timeline divider (`"Switched harness to ..."`), and seeds the new harness's first `session/new` prompt with `buildHandoffSummary`.
