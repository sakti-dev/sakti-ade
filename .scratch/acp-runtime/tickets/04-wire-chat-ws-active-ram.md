---
id: 04-wire-chat-ws-active-ram
status: open
blocked_by:
  - 02-effect-server-sqlite-tracer
  - 03-port-chat-state-solid-v2
spec: ../spec.md
---

# Wire Chat UI to Effect WS, Active-Only RAM & `seq` Catch-Up

## Goal

Create `apps/desktop/src/shared/lib/ws-client.ts` and adapt `chat-store` to active-only renderer RAM, global `workspaceStatus`, optimistic send reconciliation, `beforeSeq` pagination, `seq` catch-up, and per-Workspace `localStorage` drafts.

## Acceptance Criteria

- Switching **Workspaces** evicts the previous Workspace's turns from renderer RAM and loads the latest 50 turns via HTTP.
- Global `workspaceStatus` keeps sidebar badges (streaming / interrupted / pending approval) live for all **Workspaces**.
- Optimistic user messages reconcile with server `turn.ack`; WS reconnects catch up via monotonic `seq`.
- Unsent composer drafts persist per `workspaceId` in `localStorage`.
