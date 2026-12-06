---
id: 03-live-acp-config-and-compact
status: ready-for-agent
blocked_by:
  - 01-live-turn-control-queue-and-resume
spec: ../spec.md
---

# 03: Live ACP `configOptions`, Context Usage Timeline, & `/compact`

**What to build:** Replace static composer `DEFAULT_PROFILES` labels with live ACP `configOptions` (**Model**, **Thinking**, and **Permission** `mode`) synced via `workspace.config` and `session/set_config_option` (persisted per workspace in SQLite), add Orca-style `AcpContextTimeline` coalescing for `usage_update` (`workspace.usage`), and implement `/compact` in `absorbCompaction` mode so raw compaction churn collapses into a clean timeline divider.

**Blocked by:** `01: Live Turn Control, Server Queue/Steer, & Resume All`

**Status:** ready-for-agent

- [ ] `@sakti-code/server` captures `configOptions` returned by `session/new` / `session/load` / `session/set_config_option`, normalizes `model` (including `_meta.thinking_levels`), `thinking`/`thought_level`, and `mode`, emits `workspace.config` over WebSocket, and persists selected `model_id` / `thinking_level` on `workspaces`.
- [ ] Changing Model, Thinking, or Permission mode in the composer writes via `workspace.setConfig` → ACP `session/set_config_option` (and syncs Permission `mode` cleanly alongside client permission handling).
- [ ] Orca-style `AcpContextTimeline` helper coalesces ACP `usage_update` frames into deduplicated `workspace.usage` (`{ used, size }`) events and preserves `size` across `session/load` reattach.
- [ ] Sending `/compact` marks the active turn as `absorbCompaction`, suppresses raw compaction thinking/text chunks from normal assistant bubbles, and settles into a single durable timeline notice/divider (`Context compacted`, skipped warning, or failure error).
- [ ] When `compactionUsageIsStale` applies, pre-compaction `usage_update` spikes during `/compact` are ignored and `used` resets cleanly on completion (retaining prior usage if cancelled or failed).
- [ ] Server E2E and desktop runtime tests verify live `configOptions` round-trip, `/compact` divider persistence, and `usage_update` coalescing.
