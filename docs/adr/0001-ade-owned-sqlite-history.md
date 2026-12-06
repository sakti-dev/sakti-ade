# 0001: ADE-Owned Canonical History in SQLite

- **Status**: Accepted
- **Date**: 2026-12-04

## Context

Sakti Code is an Agentic Development Environment (ADE) that communicates with multiple external **Harnesses** (starting with Mistral Vibe and Antigravity, plus a future custom harness) over ACP. Users can run multiple **Missions** in parallel, switch harnesses per **Workspace**, and force-close/reopen the desktop app.

We needed to decide:

1. Whether the ADE or each Harness owns the canonical chat history and Mission state.
2. Where that state is persisted.

## Decision

1. **ADE-owned canonical history**: Sakti Code owns the canonical conversation transcript and Mission metadata, storing normalized UI/ACP-aligned blocks (`user`, `assistant_text`, `thinking`, `tool_call`, `diff`, `permission_request`, plus an optional `rawPayload` JSON column for debugging). Each **Workspace** maps to `(harnessId, harnessSessionId)`.
2. **SQLite in Electron `userData`**: Persist Projects, Missions, turns/blocks, and pending permission requests in a local SQLite database inside Electron's `userData` directory.
3. **Clean repositories**: Repo-local `.sakti/` directories are reserved strictly for declarative configuration (skills, commands, agents) and never for runtime chat/mission state.
4. **UI session split**: Lightweight UI state (active project, open tabs per workspace) remains in `localStorage` (`SessionProvider`).
5. **Resume & handoff**: On reopen with the same harness, attempt ACP `session/load` with `harnessSessionId`; if unsupported, expired, or switching to a different harness, start `session/new` and inject a compact handoff from SQLite. Switch timeline dividers (`Switched from X to Y`) defer until `session/new` opens on the new harness, while idle `A -> B -> A` toggles preserve the prior native session (see [0003 Profile Sync and Harness Handoff](0003-profile-sync-and-harness-handoff.md)). Incomplete turns from a force-close are marked `interrupted` and surfaced via a non-blocking top-right **Resume All** toast.

## Consequences

- **Pros**:
  - Seamless harness switching and offline history inspection.
  - Survives harness crashes and `localStorage` size limits.
  - Keeps user git repositories and worktrees free of runtime state files.
- **Cons**:
  - Requires maintaining a normalized block schema and SQLite migrations as ACP evolves.
  - Switching harnesses mid-mission relies on a context handoff rather than native harness thread state.
