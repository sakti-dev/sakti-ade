---
id: 02-electron-runtime-bootstrap
status: open
blocked_by:
  - 01-wire-chat-view-timeline
spec: ../spec.md
---

# Bootstrap WsClient & Permission Reply in Renderer

## Goal

Connect `createWsClient` and `connectChatRuntime` on Electron renderer startup using the server URL/token from preload, and wire `TopRightQueues` `onPermissionReply` in `app.tsx` to `wsClient.send({ type: "permission.reply", ... })`.

## Acceptance Criteria

- Renderer startup creates a `WsClient`, calls `connect()`, and registers it via `connectChatRuntime(client, baseUrl, token)`.
- `TopRightQueues` `onPermissionReply` sends `permission.reply` over the active `WsClient`.
- Switching workspaces in `workspace-store` triggers `switchWorkspace(workspaceId)`.
