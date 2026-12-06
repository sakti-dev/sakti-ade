---
id: 03-live-turn-control-and-acp-config
label: wayfinder:grilling
status: closed
blocked_by: []
---

# Live Turn Controls, ACP Config Options, and Resume All

## Question

What are the exact server/WS protocol and composer UI contracts for Stop (`chat.cancel` → ACP `session/cancel`), live ACP `configOptions` sync (`model`, `thinking`, `mode` via `session/set_config_option`), `/compact` execution, and the interrupted-turn **Resume All** recovery toast (`workspace.resume`), while preserving a clean extension seam for future per-role agent **Profiles** (`plan` / `build` / `review`)?

## Resolution

### 1. Composer Keybindings, Stop (`session/cancel`), & Queued Messages + Steer
- **Enter vs Newline**: Pressing `Enter` sends immediately when the workspace is idle and enqueues into the follow-up queue when streaming (`Shift+Enter` inserts a newline).
- **Stop (`chat.cancel`)**: While `workspaceStatus() === "streaming" | "needs_approval"`, the Send button swaps to a Stop button (`■`). `chat.cancel` sends ACP `session/cancel` without killing the subprocess (keeping conversation state warm), settling open blocks and pending permissions with `status: "cancelled"`, and recycling the subprocess only if `session/prompt` fails to unwind within a bounded timeout (e.g., 3s).
- **Server-Owned Queue & Steer**: Queued follow-up messages are owned by `@sakti-code/server` (`chat.queue`, `chat.steer`, `chat.queueEdit`, `chat.queueDelete`; replayed on `workspace.subscribe`) so background Missions keep draining cleanly and survive reloads.
  - Auto-drain pops the next queued message only when a turn finishes with `status: "completed"`; it pauses automatically on `"cancelled"`, `"interrupted"`, or `"error"`.
  - Queued cards render cleanly above the composer with **Steer** (labeled `Interrupt & send` on cancel-to-steer harnesses like `vibe-acp`, and `Steer` on concurrent `promptSteers` harnesses like `agy`; shortcut `Cmd/Ctrl+Shift+Enter` on the head card), **Edit** (returns text to composer), and **Remove**.
  - **Steer execution**: On concurrent-steer harnesses (`promptSteers: true`), dispatches a concurrent `session/prompt` (max 2 on the wire: `active` + `steering`, promoting `steering` once `active` finishes). On non-concurrent harnesses (`vibe-acp`), triggers `session/cancel` (`cancelForSteer`), awaits unwind (or recycles on timeout), and runs the steered message immediately.

### 2. Live ACP `configOptions` (`model`, `thinking`, `mode`) & Profile Seam
- Server forwards live `configOptions` returned by `session/new` / `session/load` / `session/resume` / `session/set_config_option` over WS (`workspace.config`), replacing static `DEFAULT_PROFILES` in the composer with real **Model** and **Thinking** selectors (respecting per-model `_meta.thinking_levels`) and syncing `PermissionSelector` changes to ACP `mode` alongside client auto-approval.
- Per-workspace `(harnessId, modelId, thinkingLevel)` overrides persist in SQLite so future per-role agent **Profiles** (`plan` / `build` / `review`) plug directly in as workspace defaults without rework.

### 3. Interrupted-Turn **Resume All** (`interrupted.summary` & `workspace.resume`)
- On startup / WS connect, `@sakti-code/server` inspects workspaces whose latest turn ended `'interrupted'` and emits `interrupted.summary` to populate `TopRightQueues`.
- Clicking **Resume All** dispatches `{ type: "workspace.resume", workspaceIds }`, reopening each interrupted workspace's ACP session (`session/load`/`session/resume` or `session/new` + SQLite handoff) and running a compact continuation prompt in parallel.

### 4. Orca-Aligned `/compact` & `usage_update` (`workspace.usage`)
- Server implements Orca's `AcpContextTimeline` coalescing to emit deduplicated `workspace.usage` updates from ACP `usage_update` frames (preserving window size across `session/load` reattach).
- Typing `/compact` runs an `absorbCompaction` turn: raw compaction text/thinking chunks are suppressed from normal chat bubbles and settled into a single clean timeline notice/divider (`Context compacted`, skipped warning, or failure error). For harnesses with `compactionUsageIsStale` (`agy`), pre-compaction `usage_update` frames during `/compact` are suppressed and `used` resets to unknown on success (preserving pre-compaction usage on cancel/failure).

