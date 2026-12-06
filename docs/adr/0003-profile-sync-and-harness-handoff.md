# 0003: Profile Sync Precedence, Catalog Caching, and Deferred Harness Handoff

- **Status**: Accepted
- **Date**: 2026-12-07

## Context

Sakti Code lets users define named **Profiles** on `#/settings` mapping **Plan**, **Specify**, **Build**, and **Adversarial Review** roles to concrete `(harnessId, modelId, thinkingLevel)` defaults, while also allowing per-workspace harness/model overrides from the composer and seamless mid-workspace switching between harnesses (`vibe-acp` and `antigravity`).

Three subtle timing bugs arise if UI selection, Profile propagation, and ACP handoff are conflated:

1. Switching a Profile or workspace harness dropdown is selection _intent_, not an actual conversation turn on the new runtime: toggling `A -> B -> A` while idle must restore workspace `A`'s native ACP session without losing context or emitting spurious chat dividers.
2. Persisting a switch notice eagerly on click places the divider when the user hasn't chatted yet (or switches back), and pushing live notices with `addNotice` appends _under_ the optimistic user prompt instead of above it.
3. Newly selected harnesses show empty Model/Thinking menus before a turn runs unless previously discovered `configOptions` are cached in SQLite and cleared cleanly when incompatible across harnesses.

## Decision

1. **Profile Precedence & Null Hydration (`settings-surface.ts`, `chat-hub.ts`, `history-store.ts`)**:
   - `workspaces.harness_id = NULL` inherits the active Profile's role (`resolveInitialWorkspaceHarness`); `hydrateWorkspaceState` persists that resolution without marking an override.
   - Manual `workspace.setHarness` or `workspace.setConfig` sets `overrides_profile = true` until `workspace.resetToProfile`.
   - Updating or activating a Profile (`updateProfile`, `setActiveProfileId`, `deleteProfile`) immediately syncs **idle** non-overridden workspaces via `syncFollowingWorkspaces`, and stages **busy** workspaces in `pendingProfileSync` until `endTurn` finishes.

2. **Idle `A -> B -> A` Session Continuity & Preference Clearing**:
   - `switchWorkspaceHarnessState` recycles only the active workspace subprocess, tracks the outgoing `(harnessId, harnessSessionId)` in `previousSessionByWorkspace`, restores it if the user toggles back before opening a session on `B`, and clears `model_id` / `thinking_level` when crossing harnesses (`clearPrefs: true`).
   - `harness_settings.catalog_json` caches live `configOptions` whenever discovery or `ensureSession` runs so `emitWorkspaceConfigSnapshot` can populate Model/Thinking selectors before spawning the new harness.

3. **Deferred Handoff & Pre-Turn `"Switched from X to Y"` Divider**:
   - Eager UI selection (`workspace.setHarness` / Profile sync) records no timeline notice.
   - Inside `attemptTurn` on `!alreadyOpened`, only after `connection.ensureSession(...)` and `setWorkspaceSession(...)` succeed, `emitDeferredSwitchNotice` calls `recordHarnessSwitchNoticeBeforeTurn`:
     - Looks up the latest prior non-notice turn (`EXISTS (SELECT 1 FROM blocks b WHERE b.turn_id = turns.id AND b.kind != 'notice')` and `harness_id IS NOT NULL`).
     - Returns `null` on empty chats, failed pre-session turns, or same-harness turns (`from === to`, including idle `A -> B -> A` toggles).
     - Shifts `turns.seq` via two-phase negation (respecting the unique `(workspace_id, seq)` index) and `blocks.seq`, inserts `"Switched from <FromLabel> to <ToLabel>"` immediately ahead of `targetTurnId`, and broadcasts `acp.update` with `beforeTurnId: targetTurnId`.
   - `buildHandoffSummary` skips notice-only turns so dividers never pollute future cross-harness handoff summaries.
   - Renderer `handleAcpUpdate` routes notices carrying `beforeTurnId` to `addNoticeBeforeTurn`, splicing a standalone divider turn ahead of `targetTurnId` and reindexing `msgLocation` so live order matches SQLite reload order.

4. **Dialect-Specific Handoff & Interactions**:
   - `antigravity` delivers SQLite handoff via `_meta.antigravity.systemPrompt.append` on `session/new`, supports `promptSteers: true`, surfaces `interaction/ask` questionnaires and security warnings on permission cards, and triggers `agy --login` banners on auth errors.
   - `vibe-acp` delivers SQLite handoff via a first-turn prompt prefix (`instructionsDelivery`).

## Consequences

- **Pros**:
  - Clean separation between selection intent and actual agent handoff across every entry point (composer dropdown, Profile edits/switches, `resetToProfile`, Plan-to-Build, review turns).
  - Live WebSocket timeline and SQLite reload order match unconditionally (`[X turns] -> [Switched from X to Y] -> [Y first prompt + reply]`).
  - Failed spawns or cancelled auth prompts on the target harness never leave orphan switch dividers in history.
- **Cons**:
  - Pre-turn insertion shifts downstream `turns.seq` and `blocks.seq` inside a transaction and reindexes `msgLocation` in the renderer store.
