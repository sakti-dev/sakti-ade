---
label: ready-for-agent
title: Sakti Code v1 End-to-End Workspace Spec
---

# Sakti Code v1 End-to-End Workspace

## Problem Statement

While Sakti Code's foundational Effect v4 runtime and Mistral Vibe chat pipeline work end-to-end for a single streamed exchange, the workspace shell still relies on hardcoded seed projects, mock file/context panes, static profile placeholders, no live turn controls (`Enter` send, cancel, message queuing/steering, compaction, or **Resume All** completion), no real **Plan** → **Mission** git worktree delegation, and only a single hardcoded `vibe-acp` harness. As a result, a developer cannot yet manage real local repositories, run parallel isolated **Missions**, switch or combine **Harnesses** (`vibe-acp` and Antigravity `agy`), inspect real workspace files/diffs/context, or control live turns reliably.

## Solution

Turn Sakti Code into a complete, SQLite-backed desktop coding agent environment owned by the Effect v4 server (`@sakti-code/server`) and rendered cleanly in Electron + SolidJS v2:

- **Real Projects, Scripts & Plan Delegation**: Persist registered **Projects** in SQLite (`userData`), onboard uninitialized folders safely with `AGENTS.md` and multi-runner declarative scripts, expose a role-scoped Streamable HTTP `/mcp` server so **Plan** spawns **Missions** into managed git worktrees, and guide each **Mission** through **Todo** (`specify` + **Approve to Build** gate), **In Progress** (`build` ↔ fresh-session `adversarial review`), **In Review** (deterministic merge + single-turn worktree conflict recovery), and **Done** / **Archived**.
- **Live Turn Control & Context Compaction**: Let users press `Enter` to send or queue messages, stop in-flight turns gracefully via ACP `session/cancel`, edit/remove/steer server-queued follow-up prompts, control live ACP `configOptions` (`model`, `thinking`, `mode`), recover interrupted turns in parallel via **Resume All**, and run `/compact` into compact timeline dividers alongside live `usage_update` metrics.
- **Multi-Harness Runtime & Per-Role Profiles**: Unify `vibe-acp` and Antigravity (`agy`) behind composable dialect hooks and a shared harness registry with host auth + conditional full-access flags, allow mid-workspace harness switching via SQLite handoff, persist 4-role **Profiles** (`plan`, `specify`, `build`, `review`) backed by real discovered model catalogs, and house settings in a dedicated `#/settings` page.
- **Live Inspector & File/Diff Tabs**: Replace static file trees and mock memory bars with workspace-scoped **Files** (`Names`, `Contents`, git status badges), read-only syntax-highlighted File/Diff **Tabs** behind a Monaco-ready viewer seam, and **Context** (**Standard Memory**) grounded in live ACP token usage, real discovered repo instructions, and canonical SQLite history.

## User Stories

1. As a developer, I want to add a local folder as a **Project** via a native OS folder picker in the project dock, so that my real repositories persist across restarts instead of using hardcoded placeholders.
2. As a developer, I want adding a non-git or fresh folder to succeed with an optional non-blocking **"Run Project Onboarding"** action in **Plan**, so that **Plan** can initialize git, author instructions, and set up project scripts for me cleanly.
3. As a developer, I want monorepo or project scripts declared in declarative project config to appear in a workspace **Run** menu and launch into workspace-scoped **Tabs** inside the active **Workspace** directory, so that I can run servers, web apps, and checks independently on both `main` and **Mission** worktrees.
4. As a developer, I want **Plan** to delegate tasks via built-in MCP (`create_mission`) into isolated git worktrees inside Electron `userData` with symlinked ignored dependencies, so that parallel **Missions** never pollute my project tree or block each other.
5. As a developer, I want every new **Mission** to start in **Todo** (`specify`) and pause at an **Approve to Build** gate once we align on the specification, so that the agent never starts coding before we agree on scope.
6. As a developer, I want a **Mission** in **In Progress** to undergo an automated **Adversarial Review** in a fresh, zero-history ACP session before reaching **In Review**, so that implementation bias does not hide bugs.
7. As a developer, I want **Complete & Merge** in **In Review** to merge cleanly into `main`—or abort the merge on conflict, keep the **Mission** in **In Review**, and run a single conflict-resolution turn inside the worktree—so that `main` never gets left half-merged and resolved conflicts don't trigger a full build/review loop.
8. As a developer, I want **Mark Done without merging** and **Archive** actions on **Missions**, so that external-PR workflows work and archiving frees worktree disk space while keeping the git branch and chat transcript readable.
9. As a developer, I want pressing `Enter` in the composer to send when idle and enqueue when streaming (`Shift+Enter` for newline), so that messaging feels fast and matches Orca/modern desktop chat UX.
10. As a developer, I want a **Stop** button while a turn is running that sends ACP `session/cancel` without killing the subprocess unless cancellation stalls, so that stopping is fast and preserves warm session state.
11. As a developer, I want queued follow-up messages owned by the server with **Steer** / **Interrupt & send**, **Edit**, and **Remove** actions, so that background **Missions** keep draining and reloading the app never drops queued prompts.
12. As a developer, I want `/compact` to compress context cleanly and collapse raw compaction noise into a single timeline divider (`Context compacted`), so that my **Chat** remains readable.
13. As a developer, I want clicking **Resume All** in the top-right recovery toast to actually reopen and continue all interrupted **Workspaces** in parallel, so that force-closed sessions recover cleanly.
14. As a developer, I want to run **Antigravity (`agy`)** alongside `vibe-acp` using my existing host Antigravity login without leaked environment variables breaking keyring authentication, so that I can use both Google/Claude Antigravity models and Mistral Vibe in the same workspace.
15. As a developer, I want **Plan** to assign a specific **Harness** per **Mission**, and I want to switch a **Workspace**'s **Harness** mid-conversation using SQLite handoff, so that I can pick the best runtime for each task without losing conversation context.
16. As a developer, I want Antigravity tool outputs, security warnings, conditional full-access flags, and `ask_question` interactive forms (`elicitation` / `interaction_`) to render seamlessly, so that switching harnesses never breaks approvals or tool timelines.
17. As a developer, I want named **Profiles** configuring `(Harness, model, thinking level)` per role (**Plan**, **Specify**, **Build**, **Adversarial Review**) populated from real discovered models inside a dedicated `#/settings` page, so that `specify` can use a stronger reasoning model than `build` and `review` can cross-check with a different model or harness.
18. As a developer, I want manual Harness/Model/Thinking overrides in a **Workspace**'s composer to stay pinned on that **Workspace** without being overwritten by global **Profile** switches, so that per-task tweaks stay predictable.
19. As a developer, I want the right **Inspector**'s **Files** pane (`Names`, `Contents`, live git badges, **Changes** filter) and center File/Diff **Tabs** to browse real files and diffs inside the active **Workspace** directory, so that I can inspect code directly before merging.
20. As a developer, I want **Context** (**Standard Memory**) in the **Inspector** to show live ACP token usage, real discovered workspace instruction files (`AGENTS.md`, skills, commands, role briefs), and SQLite conversation history—with **Observational Memory** clearly marked disabled (`Soon`)—so that there are zero fake placeholder bars in v1.

## Implementation Decisions

- **SQLite Domain Persistence (`@sakti-code/server`, ADR 0001 & ADR 0002)**:
  - Extend the Effect v4 server's SQLite schema with:
    - `projects` (`id`, `name`, `root_path` unique, `default_branch`, timestamps) replacing static renderer seed lists.
    - `workspaces` extensions (`project_id`, `kind`, `phase`, `status`, `goal`, `spec_summary`, `base_branch`, `branch_name`, `worktree_path`, `review_round`, `harness_id`, `harness_session_id`, `model_id`, `thinking_level`, `overrides_profile`) retaining `turns` and `blocks` provenance (`harness_id`, `harness_session_id`) per turn.
    - `queued_messages` (`id`, `workspace_id`, `position`, `text`, `created_at`) for durable server-owned follow-up queues.
    - `profiles` + `harness_settings` (`active_profile_id`, 4-role JSON/columns mapping `plan` / `specify` / `build` / `review` → `{ harnessId, modelId, thinkingLevel }`, per-harness `binary_path` override, and cached live `model_catalog`).
- **Built-in Streamable HTTP `/mcp` & Git Worktree Manager**:
  - Serve an authenticated Streamable HTTP `/mcp` endpoint (`x-sakti-token` + `x-sakti-workspace-id` headers) directly on `@sakti-code/server`, tolerating pre-init discovery (`server/discover` → JSON-RPC `-32601 Method not found`) before `initialize` / `tools/list` / `tools/call` so both `vibe-acp` and `agy acp` connect without a stdio bridge.
  - Enforce workspace-kind tool scoping on `/mcp`: **Plan** sessions receive only `create_mission`, `list_missions`, and `get_mission`; **Mission** sessions receive only `transition_mission`.
  - Worktree allocation creates `<userData>/worktrees/<projectId>/<missionSlug>` on `sakti/<missionSlug>` (auto-suffixed `-2`, `-3` on collision), symlinks top-level gitignored dependency caches (`node_modules`, `.venv`, `target`) when absent in worktree, and validates repository commit presence before creation.
- **Mission Phase State Machine**:
  - `todo (specify)` → inline **Approve to Build** gate on `transition_mission({ to: "build", specSummary, branchName? })` → `in_progress (build)` (applying the Profile's `build` role config automatically unless `overridesProfile` is set, updating live via `session/set_config_option` or recycling onto the `build` harness seeded with `specSummary` + SQLite handoff).
  - `transition_mission({ to: "review" })` spawns a fresh, zero-history ACP session using the active Profile's `review` role given only `specSummary`, `git diff <baseBranch>..HEAD`, and `worktreePath`, returning actionable findings to `build` (bounded max rounds, e.g., 3) or advancing cleanly to `in_review`.
  - `Complete & Merge` checks clean root working tree and runs `git merge --no-ff`; on failure/conflict it immediately executes `git merge --abort`, keeps the **Mission** in `in_review`, and runs a single conflict-resolution turn in the worktree before retrying merge. `Archive` removes only the worktree while preserving branch refs and read-only SQLite chat history.
- **Unified ACP Runtime (`HarnessRegistry` & `AcpDialect`)**:
  - Replace single-harness hardcoded launch assumptions with a `HarnessRegistry` (`vibe-acp`, `antigravity`, test mock override) supporting multi-candidate binary resolution (guarding against stale PATH entries and minimal Electron GUI `PATH`), `initialize` preflight availability checks, and per-harness Settings path overrides.
  - Parameterize the shared ACP client/session engine via composable `AcpDialect` hooks:
    - `resumePreference`: `"load"` (`vibe-acp`) vs `"resume"` (`agy`).
    - `instructionsDelivery`: `_meta.antigravity.systemPrompt.append` on `session/new` (`agy`) vs first-turn prompt framing (`vibe-acp`).
    - `promptSteers`: concurrent max-2 steering prompts (`agy`) vs `cancelForSteer` (`vibe-acp`).
    - `compactionUsageIsStale`: suppress pre-compaction summarization `usage_update` during `/compact` and reset `used` on success (`agy`).
    - Antigravity-specific handling: host `~/.gemini` auth + `scrubAntigravityAcpEnvironment` (stripping Crashpad pipes and unconfigured Google/Gemini/AGY_ACP env vars), `-32000` sign-in recovery prompt, conditional `--dangerously-skip-permissions` when spawning in `full_access` (auto-approving requests on upgrade without restart; transparently recycling via `session/resume` only on `full_access` → restricted downgrade), `clientCapabilities: { elicitation: { form: {} } }` + never auto-approving `interaction_` permissions, `_meta["agy.security.warning"]` surfacing, tool field normalization (`CommandLine`/`Cwd`/`combinedOutput`/`exitCode`), and poisoned/lost session detection.
  - Mid-workspace harness switching (idle only) closes only that workspace's ACP subprocess, clears `harness_session_id`, appends a switch timeline divider, and launches the new harness with `buildHandoffSummary` from SQLite.
- **Live Turn Control, `configOptions`, Compaction, & Resume All**:
  - Keyboard: `Enter` sends (idle) or enqueues (streaming); `Shift+Enter` inserts newline; `Cmd/Ctrl+Shift+Enter` steers head queue item.
  - Server queue commands (`chat.queue`, `chat.steer`, `chat.queueEdit`, `chat.queueDelete`) auto-drain only on `"completed"` turns and pause on `"cancelled"`, `"interrupted"`, or `"error"`.
  - Graceful Stop (`chat.cancel`) sends ACP `session/cancel` without killing warm subprocesses (recycling only after ~3s unwind timeout) and settles open blocks/permissions as `"cancelled"`.
  - Coalesced ACP `usage_update` feeds `workspace.usage`; `/compact` runs in `absorbCompaction` mode into a single timeline divider; `workspace.config` syncs live `model` (respecting `_meta.thinking_levels`), `thinking`/`thought_level`, and `mode` via `session/set_config_option`; `interrupted.summary` + `workspace.resume` recovers interrupted workspaces in parallel.
- **Per-Role Profiles, `#/settings` Page, & Workspace Inspector/Tabs**:
  - Dedicated `#/settings` route via existing `@solidjs/router` (`General`, `Profiles`, `Harnesses`), backed by `POST /harnesses/:id/discover` (**Refresh Models**). `Observational Memory` remains visible but disabled (`Soon`) with runtime locked to **Standard Memory**.
  - Workspace HTTP endpoints (`tree` via `git ls-files` + `git status`, `search` via `rg --json`, `content`, `diff`) feed `Files` (`Names`, `Contents`, `Changes` filter), refreshing on turn end, file-mutating tool completion, and panel focus. File/Diff **Tabs** render read-only highlighted code + unified diffs behind a swappable `FileViewer` interface prepared for post-v1 Monaco integration, plus external editor launch.
  - **Context** renders live ACP token usage (`usage_update` + estimated breakdown), discovered repo/project instruction/command accordions (`AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, project scripts/skills/rules, active role brief, ACP `availableCommands`), and canonical SQLite turn history.

## Testing Decisions

- **Server HTTP / WebSocket / MCP + SQLite + Mock ACP Seam (Primary Backend Seam)**:
  - _Prior art_: existing Effect v4 server E2E test harness driving HTTP/WS + SQLite + stdio mock ACP subprocess.
  - _Behavior verified_: Project/Profile SQLite CRUD, Streamable HTTP `/mcp` scoping + `server/discover` handling, real git worktree creation/symlinking/merge/conflict abort + recovery turn, `HarnessRegistry` binary discovery + `AcpDialect` hooks (both `vibe-acp` and `agy` simulated dialects, conditional flags, `elicitation`, tool normalization), queue/steer/cancel/`configOptions`/`/compact`/`workspace.resume`, and workspace file/search/diff/instruction discovery routes.
- **Desktop SolidJS v2 Store & UI Integration Seam (Primary Frontend Seam)**:
  - _Prior art_: existing desktop app & chat runtime Vitest + `@solidjs/testing-library` suites with mock WS/HTTP bridge.
  - _Behavior verified_: `ProjectDock` onboarding, **Plan** → **Mission** **Approve to Build** / **In Review** merge & conflict UX, `.sakti/scripts.json` multi-runner tabs, `Enter` queue/steer/stop controls, live composer Profile/Harness/Model/Thinking pickers, `#/settings` navigation + Profile editor, **Files** `Names`/`Contents`/Diff Tabs, and **Context** (`Standard Memory`) accordions (plus resolving the 2 pre-existing failing step unit tests and updating prototype `inspector` test assertions).
- **Electron Main / Preload Bridge Seam**:
  - Verify folder picker (`dialog.showOpenDialog`) and external editor IPC wiring cleanly at the preload boundary.

## Out of Scope

- **Observational Memory**: Toggle marked disabled (`Soon`) in Settings; runtime locked to **Standard Memory** until ACP observation injection is designed.
- **Custom External MCP Registry**: External 3rd-party MCP servers continue using each harness's native config (`~/.vibe`, `~/.gemini`).
- **Isolated Multi-Account `--gemini-dir` Antigravity Homes**: Host `~/.gemini` keyring auth + env scrubbing only in v1.
- **Full Inline Monaco Code Editor**: Uses read-only highlighted File/Diff Tabs behind a clean `FileViewer` seam for future Monaco replacement.
- **Custom Sakti Code Harness & Standalone `sakti` CLI**.

## Further Notes

- Grounded in [GLOSSARY.md](../../GLOSSARY.md), [PRODUCT.md](../../PRODUCT.md), [DESIGN.md](../../DESIGN.md), [ADR 0001](../../docs/adr/0001-ade-owned-sqlite-history.md), and [ADR 0002](../../docs/adr/0002-effect-server-websocket.md).
- Wayfinder planning trail: [map.md](map.md) and research/issue logs [01](issues/01-antigravity-acp-dialect-research.md)–[06](issues/06-per-role-agent-profiles.md).
- Implementation tickets: [tickets/](tickets/).
