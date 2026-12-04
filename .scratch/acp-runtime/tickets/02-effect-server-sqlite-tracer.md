---
id: 02-effect-server-sqlite-tracer
status: open
blocked_by: []
spec: ../spec.md
---

# Effect v4 Server + SQLite + Mock ACP End-to-End Tracer

## Goal

Stand up the supervised in-process Effect v4 HTTP/WebSocket server in Electron Main, Drizzle + `better-sqlite3` (WAL) 5-table schema in `userData`, Electron `preload` `{ httpUrl, wsUrl, token }` handoff, and a mock ACP stdio harness.

## Acceptance Criteria

- Effect v4 HTTP/WS server binds `127.0.0.1:0` with a per-launch `authToken` exposed via `preload` (`contextBridge`).
- Drizzle schema (`projects`, `workspaces`, `turns`, `blocks`, `pending_permissions`) with `next_seq` and buffered ~250ms streaming flushes.
- `vitest` integration test drives real HTTP (`GET /workspaces/:id/turns?beforeSeq=...&limit=50`) and WebSocket (`chat.send` → `acp.update` → SQLite persistence) against a mock ACP JSON-RPC stdio harness.
- `vp run -r typecheck` and `vp run -r test` pass.
