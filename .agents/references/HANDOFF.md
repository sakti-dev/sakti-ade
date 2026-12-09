# Session Handoff (2026-12-07)

## Latest Update — Orchestration Restart Parking (2026-12-10)

- **Branch / HEAD**: `main` through `8c712a9`, building on the earlier orchestration reliability work at `40c95a8`.
- **Restart behavior**: startup recovery hard-parks stale `starting`, `running`, and `parked` attempts as `interrupted`; it does not schedule work, retry tasks, or wake the Leader. The run remains non-schedulable until the human presses **Resume All**.
- **Resume behavior**: Resume All revives the same attempt, worker workspace, worktree, branch, and saved harness context. Capacity-skipped attempts revive when a slot frees. Missing worktrees fall back to a fresh attempt; failed session delivery falls back to a fresh attempt on the same worktree and branch. Parked attempts stay `parked` and their outstanding question is re-briefed to the Leader.
- **Leader / UI contract**: `manage_task retry` and `split` refuse interrupted runs with the canonical Resume All message; every Leader prompt teaches the gate. The desktop DAG shows an **Interrupted** badge and **Resume All** action.
- **Schema**: migration 23 rebuilds the run/attempt tables to widen CHECK constraints and adds `revival_count` / `last_revived_at`; interrupted attempts are protected from reaping/sweeping but hold no capacity.
- **Decision record**: [docs/adr/0005-restart-parking-and-resume-in-place.md](docs/adr/0005-restart-parking-and-resume-in-place.md).
- **Verified**: root `pnpm test` passed (`11/11` tasks; server 651 tests, desktop 350 tests); root `pnpm typecheck` passed (`7/7`); changed-line Ultracite findings: 0. Migration 23 applied to a copy of the live DB with `integrity_check = ok`, no foreign-key violations, 16 attempts / 1 run preserved, and the live-attempt index including `interrupted`.
- **Remaining**: manual desktop smoke — restart mid-mission, confirm nothing launches and the UI shows Interrupted, then press Resume All and confirm the same workers continue in their worktrees.

The remainder of this file is the earlier 2026-12-07 handoff snapshot.

## Current Repo State

- **Branch / HEAD**: `main` through `23a4aec` (building on `.scratch/sakti-v1-completion` tickets 01–08 at `2577b20`).
- **Recently Landed Commits (`e1bf4b0`, `23a4aec`)**:
  1. **Turborepo -> Vite+ migration**: Removed `turbo.json`; configured native Vite+ task caching and package dependency ordering in `vite.config.ts`, `apps/desktop/vite.config.ts`, `package.json`, `apps/desktop/package.json`, `.gitignore`, and `pnpm-workspace.yaml` (pinning `vite@*` to `@voidzero-dev/vite-plus-core@8.4.0`).
  2. **Dev CORS preflight fix**: Updated `OPTIONS` `Access-Control-Allow-Methods` / headers in `packages/server/src/server/chat-server.ts` so `PUT`/`DELETE` mutations succeed from `http://localhost:5173`.
  3. **Orca-aligned Profile sync, null hydration & session continuity** (`packages/server/src/hub/settings-surface.ts`, `packages/server/src/hub/chat-hub.ts`, `packages/server/src/history/history-store.ts`, `apps/desktop/src/domains/settings/`):
     - `NULL`-harness workspaces inherit the active Profile's role on open/hydration (`resolveInitialWorkspaceHarness`, `hydrateWorkspaceState`).
     - Profile updates and activations sync idle non-overridden workspaces immediately and stage busy ones in `pendingProfileSync` until `endTurn` settles (`syncFollowingWorkspaces`).
     - Idle harness switches clear incompatible `model_id`/`thinking_level` prefs, replay cached `harness_settings.catalog_json` options immediately, and preserve the outgoing `harnessSessionId` in `previousSessionByWorkspace` so idle `A -> B -> A` switch-backs restore the native session without context loss.
  4. **Deferred first-chat `"Switched from X to Y"` divider** (`packages/server/src/protocol.ts`, `packages/server/src/history/history-store.ts`, `packages/server/src/hub/chat-hub.ts`, `apps/desktop/src/domains/chat/stores/session-store.ts`, `apps/desktop/src/domains/chat/stores/chat-store.ts`):
     - No divider is written or emitted on dropdown selection or Profile sync.
     - Inside `attemptTurn`'s `!alreadyOpened` path (only after `ensureSession` + `setWorkspaceSession` succeed), `emitDeferredSwitchNotice` calls `recordHarnessSwitchNoticeBeforeTurn` to splice `"Switched from <From> to <To>"` ahead of `targetTurnId` when a prior non-notice turn exists with a different `harness_id`.
     - SQLite shifts `turns.seq` via two-phase negation (respecting unique `(workspace_id, seq)`) and `blocks.seq`; `buildHandoffSummary` excludes notice-only turns.
     - Live WS broadcasts `acp.update` with `beforeTurnId: targetTurnId`, which `handleAcpUpdate` -> `addNoticeBeforeTurn` splices immediately before the active user turn and reindexes `msgLocation`.
  5. **Knowledge base & ADR updates**: Added [docs/adr/0003-profile-sync-and-harness-handoff.md](docs/adr/0003-profile-sync-and-harness-handoff.md) and updated [AGENTS.md](AGENTS.md), [docs/adr/0001-ade-owned-sqlite-history.md](docs/adr/0001-ade-owned-sqlite-history.md), and this handoff doc.

## Last Verified Checks

Run right after the final code/test edits:

- `pnpm exec oxfmt --check` on all edited source/test/doc files: passed
- `pnpm typecheck` (`7/7` tasks): passed
- `pnpm build`: passed
- `pnpm test` (`11/11` tasks):
  - `@sakti-code/server`: `12` test files, `87` tests passed
  - `@sakti-code/desktop`: `53` test files, `296` tests passed
  - `@velomark/core` (`22` files / `213`), `@velomark/math` (`1` / `11`), `@velomark/mermaid` (`1` / `12`), `@velomark/code` (`1` / `22`): passed

## Recommended Next Actions for Incoming Agent

1. **Live Electron runtime verification** (automated suite uses `mock-acp-harness.ts`; real UI/runtime smoke tests against live `agy` and `vibe-acp` binaries have not been re-run since these fixes):
   - Launch dev Electron app and test `#/settings` Profile updates (`PUT /settings/profiles/:id`), Plan/Mission dropdown switches, `A -> B -> A` toggles, and real first-chat `"Switched from X to Y"` rendering before/after reload.
2. **Remaining workspace / product items**:
   - Push local `vendor/velomark` submodule commits to `sakti-dev/velomark` when requested.
   - Check Observational Memory support or post-ticket-08 features with the user once live verification is complete.

## Quick Reference & Gotchas

- Read [AGENTS.md](AGENTS.md) and [docs/adr/0003-profile-sync-and-harness-handoff.md](docs/adr/0003-profile-sync-and-harness-handoff.md) before modifying Profiles, harnesses, ACP sessions, or notices.
- Use **Vite+ (`vp`)** (`pnpm typecheck`, `pnpm build`, `pnpm test`), never `turbo`; run `vendor/velomark` tests from workspace root rather than standalone `pnpm install` inside the submodule.
- Use `orca-ide` (`--agent mistral-vibe`) for worker orchestration if spawning Orca workers.
