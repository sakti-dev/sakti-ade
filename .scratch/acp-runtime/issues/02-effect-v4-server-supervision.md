---
id: 02-effect-v4-server-supervision
label: wayfinder:grilling
status: closed
blocked_by: []
---

# Effect v4 Server Supervision & WebSocket Protocol

## Question

How should the in-process Effect v4 HTTP/WebSocket server in Electron Main be structured—specifically its fiber supervision/self-healing strategy for crashed harness subprocesses, WebSocket message envelope (client → server commands and server → client events), and ephemeral port/token handoff to the renderer?

## Resolution

- **HTTP + WebSocket split**: HTTP for paginated history/reads (`GET /workspaces/:id/turns?beforeSeq=...&limit=50`); WebSocket for live commands (`chat.send`, `chat.cancel`, `permission.reply`, `workspace.resume`, `workspace.subscribe`) and live events (`turn.ack`, `acp.update`, `workspace.status`, `permission.request`, `interrupted.summary`).
- **Supervision & Self-healing**: Each active Workspace's ACP subprocess runs in a supervised Effect fiber. While the app is open, unexpected subprocess crashes trigger bounded `Schedule` auto-restart (up to 2–3 retries with backoff, resuming via `session/load` or `session/new` handoff); only after retries exhaust does it mark the turn `interrupted` and notify. On force-close & reopen, incomplete turns are marked `interrupted` for the top-right **Resume All** toast.
- **Localhost security**: Bind `127.0.0.1:0` with a per-launch `authToken` passed to the renderer via `preload` (`contextBridge`).
