---
label: ready-for-agent
title: ACP Runtime & Chat Architecture Spec
---

## Problem Statement

Sakti Code needs to run external coding agent **Harnesses** (starting with Mistral Vibe via `vibe-acp`) across multiple **Workspaces** (**Plan** and **Missions**) in parallel, stream responses smoothly into a virtualized **Chat** UI, and survive force-closes or harness crashes without losing conversation history or leaving background **Missions** stalled on permission prompts.

## Solution

Sakti Code runs a supervised, in-process Effect v4 HTTP/WebSocket server inside Electron Main that manages lazy-spawned ACP harness subprocesses, persists canonical normalized history and pending permissions in local SQLite (`userData`), and streams updates to a lean SolidJS v2 **Chat** store backed by a SolidJS v2-migrated `velomark` renderer and non-blocking top-right **Permission Queue** and **Resume All** recovery toasts.

## User Stories

1. As a developer, I want to send a prompt in **Chat** for any **Workspace** (**Plan** or **Mission**), so that the configured **Harness** (`vibe-acp`) executes the turn and streams the response live.
2. As a developer, I want my **Chat** message to appear immediately on send, so that the UI feels instant while the server persists and dispatches the turn.
3. As a developer, I want to run multiple **Missions** in parallel, so that several tasks can progress simultaneously without blocking each other.
4. As a developer, I want to see live status indicators (streaming, interrupted, needs approval) for every **Workspace** in the sidebar, so that I know what background **Missions** are doing.
5. As a developer, I want background **Mission** permission requests (`session/request_permission`) to surface in a non-blocking **top-right** floating queue, so that I can approve or deny them without losing focus in my active **Workspace**.
6. As a developer, I want to jump directly to a **Mission** from its permission card, so that I can inspect full context before deciding.
7. As a developer, I want all **Chat** history, tool calls, diffs, and **Mission** metadata stored in local SQLite inside Electron `userData`, so that my git repositories and worktrees stay clean.
8. As a developer, I want only the active **Workspace**'s **Chat** turns held in renderer RAM, so that memory usage stays low even with many **Missions**.
9. As a developer, I want long **Chat** histories to load in recent windows (e.g., 50 turns) with "Load earlier" and virtualization, so that scrolling remains fast.
10. As a developer, I want streaming markdown blocks to update granularly without re-rendering settled blocks, so that `velomark` renders smoothly at 60fps.
11. As a developer, I want unsent composer drafts preserved per **Workspace** in `localStorage`, so that switching **Workspaces** never loses half-written prompts.
12. As a developer, I want **Missions** to lazy-spawn their **Harness** subprocesses on demand (and tear them down when **Archived**), so that reopening the app doesn't spawn dozens of idle processes.
13. As a developer, I want incomplete turns from a force-close marked `interrupted` in SQLite and surfaced in a non-blocking **top-right** **Resume All** toast on reopen, so that nothing auto-executes blindly and I can resume all or individual **Missions** in one click.
14. As a developer, I want the Effect v4 server to automatically retry a crashed **Harness** subprocess (bounded backoff) while the app is open, so that transient crashes self-heal without losing my **Mission**.
15. As a developer, I want to switch a **Workspace**'s **Harness** and seamlessly continue with a compact handoff from SQLite, so that I am never locked into a single agent runtime.

## Implementation Decisions

- **Velomark SolidJS v2 Migration**:
  - Wire `velomark` as a git submodule under `vendor/velomark` via `pnpm-workspace.yaml`.
  - Migrate `@velomark/core` from SolidJS 1.x to SolidJS 2.x (`omitProps`/`pickProps` instead of `splitProps`, 2-arg `createEffect`, `<Context value={...}>` instead of `<Context.Provider>`, `onSettled`/effects instead of `onMount`, and v2 `<For>`/`<Show>`/`solid-js/store` compatibility).
- **Effect v4 In-Process Server & Supervision**:
  - Run an Effect v4 HTTP + WebSocket server inside Electron Main bound to `127.0.0.1:0` with a per-launch `authToken` passed to the renderer via Electron `preload` (`contextBridge`).
  - HTTP handles paginated reads (`GET /workspaces/:id/turns?beforeSeq=...&limit=50`) and health/status; WebSocket handles live commands (`chat.send`, `chat.cancel`, `permission.reply`, `workspace.resume`, `workspace.subscribe`) and live events (`turn.ack`, `acp.update`, `workspace.status`, `permission.request`, `interrupted.summary`).
  - Each active **Workspace**'s ACP subprocess runs in a supervised Effect fiber. While the app is open, unexpected crashes trigger bounded `Schedule` auto-restart (up to 2–3 retries with backoff, resuming via `session/load` or `session/new` handoff) before falling back to `interrupted`.
- **SQLite Persistence (Drizzle + `better-sqlite3` WAL)**:
  - Five normalized tables in Electron `userData`: `projects`, `workspaces` (`plan | mission`, `harness_id`, `harness_session_id`, `next_seq`), `turns` (`seq`, `harness_id`, `status`, `user_text`, `usage_json`), `blocks` (`turn_id`, `workspace_id`, `seq`, `kind`, `content_json`, `raw_payload_json`, `status`), and `pending_permissions`.
  - Buffer streaming text/thinking deltas in memory and flush `UPDATE`s to SQLite every ~250ms, plus immediately on `tool_call`, `permission`, `turn_end`, or shutdown.
- **Mistral Vibe ACP Adapter**:
  - Invoke `vibe-acp` over stdio JSON-RPC; support `session/new`, `session/load`, `session/prompt`, `session/cancel`, `session/request_permission`, and `session/update`.
  - On reopen with the same **Harness**, attempt `session/load`; if unsupported, expired, or switching **Harnesses**, start `session/new` with a compact handoff from SQLite.
- **Chat State Port & Adaptation**:
  - Port `session-store`, `token-batcher`, `create-virtual-list`, `message-timeline`, and `markdown` from the previous `sakti-code` implementation 1:1 into SolidJS v2 first (preserving `msgLocation` O(1) lookup, microtask `TokenBatcher`, and primitive-key `<For>` virtualization), then adapt to active-only renderer RAM, global `workspaceStatus`, optimistic send reconciliation, and `seq` cursor catch-up.
- **Top-Right Queues**:
  - Non-blocking **top-right** floating **Permission Queue** across all **Workspaces** and **Resume All** recovery toast on reopen.

## Testing Decisions

- **Velomark SolidJS v2 Seam**: Render `<Velomark>` in `vitest` + `@solidjs/testing-library` (jsdom) with streaming markdown, code, math, and mermaid blocks to verify SolidJS v2 compatibility without reactivity errors.
- **Effect v4 Server + SQLite + Mock ACP Harness Seam**: Run the Effect v4 HTTP/WS server in `vitest` (Node) against a temp/in-memory SQLite database and a mock ACP JSON-RPC stdio harness, driving real HTTP (`beforeSeq`) and WebSocket (`chat.send`, `acp.update`, `permission.reply`, `interrupted` recovery, bounded crash retry) end-to-end.
- **Chat UI + Virtualized Timeline Seam**: Render `<MessageTimeline>` + `chat-store` in `vitest` + `@solidjs/testing-library` driven by a mock WebSocket stream, verifying optimistic send reconciliation, microtask batching, and stable block references.

## Out of Scope

- Antigravity (`agy`) **Harness** adapter (deferred until Mistral Vibe is working end-to-end).
- Custom Sakti Code **Harness**.
- Repo-local `.sakti/` skills, commands, and agents loading.

## Further Notes

- Grounded in [0001-ade-owned-sqlite-history.md](../../docs/adr/0001-ade-owned-sqlite-history.md) and [0002-effect-server-websocket.md](../../docs/adr/0002-effect-server-websocket.md).
- Wayfinder map: [map.md](map.md).
