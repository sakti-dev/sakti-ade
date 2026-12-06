---
id: 01-live-turn-control-queue-and-resume
status: ready-for-agent
blocked_by: []
spec: ../spec.md
---

# 01: Live Turn Control, Server Queue/Steer, & Resume All

**What to build:** Fix the 2 pre-existing failing step unit tests so desktop tests start green, then deliver responsive live turn controls across SQLite, WebSocket, and `ChatView`/`TopRightQueues`: pressing `Enter` sends immediately when idle or queues when streaming (`Shift+Enter` newline), the Stop (`■`) button cancels turns gracefully via ACP `session/cancel` without killing warm subprocesses, a durable server-owned follow-up queue supports **Edit** / **Remove** / **Steer** (`Interrupt & send` via `cancelForSteer` + `Cmd/Ctrl+Shift+Enter`), and interrupted turns from restarts recover cleanly in parallel via **Resume All**.

**Blocked by:** None (can start immediately)

**Status:** ready-for-agent

- [ ] Pre-existing failing step unit tests (`collapsible-step.test.tsx`, `explore-step.test.tsx`) are fixed so full `@sakti-code/desktop` Vitest passes.
- [ ] Pressing `Enter` in the composer sends when idle and calls `chat.queue` when streaming (`Shift+Enter` inserts a newline).
- [ ] Clicking Stop (`■`) during `streaming` / `needs_approval` sends `chat.cancel` → ACP `session/cancel` without killing the subprocess (recycling only if `session/prompt` fails to unwind within ~3s), settling open blocks and pending permissions cleanly as `"cancelled"`.
- [ ] Server persists `queued_messages` in SQLite, replays them on `workspace.subscribe`, auto-drains the head message only on `"completed"` turns (pausing on `"cancelled"`, `"interrupted"`, or `"error"`), and exposes `chat.queue`, `chat.steer`, `chat.queueEdit`, and `chat.queueDelete` over WebSocket.
- [ ] Queued prompt cards above the composer render **Steer** (`Interrupt & send`, plus `Cmd/Ctrl+Shift+Enter` on the head item), **Edit** (returns text to composer), and **Remove**, and `chat.steer` executes immediately.
- [ ] On startup / WS connect, `@sakti-code/server` emits `interrupted.summary` for workspaces whose latest turn ended `'interrupted'`, and `TopRightQueues` **Resume All** dispatches `workspace.resume` to reopen sessions (`session/load` or `session/new` + SQLite handoff) and run continuation prompts in parallel.
- [ ] Server E2E and desktop runtime tests verify queue/steer, cancel unwind + timeout recycle fallback, and parallel `workspace.resume`.
