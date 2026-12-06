---
id: 06-per-role-profiles-and-settings-page
status: ready-for-agent
blocked_by:
  - 05-antigravity-adapter-and-multi-harness
spec: ../spec.md
---

# 06: Per-Role Agent Profiles (`Plan` / `Specify` / `Build` / `Review`) & `#/settings` Page

**What to build:** Replace the cramped `240px` top-right Settings popover and static `DEFAULT_PROFILES` (`"Gemini 4"`, `"Opus 4"`) with a dedicated `@solidjs/router` `#/settings` page (**General**, **Profiles**, **Harnesses**), SQLite-persisted named **Profiles** assigning `(harnessId, modelId, thinkingLevel)` across 4 roles (`plan`, `specify`, `build`, `review`), real model/thinking catalogs populated via passive session caching + `POST /harnesses/:id/discover` (**Refresh Models**), local workspace override precedence (`overridesProfile`), and automatic role transition on **Approve to Build**.

**Blocked by:** `05: Unified ACP Engine, Antigravity (agy) Adapter, & Multi-Harness Switching`

**Status:** ready-for-agent

- [ ] Clicking the top-right **Settings** gear button navigates via `@solidjs/router` (`#/settings`, with `← Back to Workspace` / `Esc` return) to a tabbed Settings page (**General**, **Profiles**, **Harnesses**).
- [ ] **Harnesses** tab displays `vibe-acp` and `antigravity` version/availability/auth status, binary path overrides persisted in SQLite, and a **Refresh Models** button triggering `POST /harnesses/:id/discover` (`initialize` + ephemeral `session/new` probe) to populate real model/thinking catalogs.
- [ ] **Profiles** tab supports creating, duplicating, editing, and deleting named Profiles (seeded with `Balanced`, `Deep`, `Fast`) across 4 role slots (`plan`, `specify`, `build`, `review`, where unset `specify` defaults to inheriting `plan`), populated from cached real ACP models (graceful `"Harness default"` fallback prior to discovery).
- [ ] **Global vs Workspace precedence**: Switching the active Profile updates defaults for new **Plan**, **Mission**, and **Adversarial Review** sessions without overwriting workspaces marked `overridesProfile: true`; manual composer edits or **Plan** `create_mission({ harnessId })` set `overridesProfile: true`, with a `"Reset to Profile default"` action in the composer.
- [ ] Clicking **Approve to Build** (`specify` → `build`) automatically applies the active Profile's `build` config when `overridesProfile === false` (updating live via `session/set_config_option` if same harness, or recycling cleanly onto the `build` harness seeded with `specSummary` + `buildHandoffSummary` if harness changed).
- [ ] Server HTTP/E2E and desktop UI tests verify Profile SQLite CRUD, **Refresh Models** discovery, `overridesProfile` precedence, `Approve to Build` role handoff, and `#/settings` navigation.
