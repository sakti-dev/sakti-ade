---
label: wayfinder:map
title: ACP Runtime & Chat Architecture
---

## Destination

A complete, decision-locked architecture (ready for `/to-spec` → `/to-tickets`) for Sakti Code's ACP runtime (Mistral Vibe first): Velomark Solid v2, supervised in-process Effect v4 HTTP/WS server, SQLite persistence, ported/adapted Chat state & virtualized timeline, and top-right Permission/Resume-All queues.

## Notes

- Canonical vocabulary: [GLOSSARY.md](../../../GLOSSARY.md)
- Architectural decisions already locked:
  - [0001-ade-owned-sqlite-history.md](../../../docs/adr/0001-ade-owned-sqlite-history.md)
  - [0002-effect-server-websocket.md](../../../docs/adr/0002-effect-server-websocket.md)
- Sequencing constraint: Migrate `velomark` (`vendor/velomark` submodule) to SolidJS v2 first, then port chat state management from `/home/eekrain/CODE/sakti-code` before adapting it.

## Decisions so far

<!-- one line per closed ticket -->
- [Effect v4 Server Supervision & WebSocket Protocol](issues/02-effect-v4-server-supervision.md): HTTP for paginated reads + WS for live streams/commands; bounded Effect `Schedule` auto-restart while open (`interrupted` on reopen); `127.0.0.1:0` + per-launch `authToken` via preload.
- [SQLite Schema, Normalized Blocks & `seq` Cursor](issues/03-sqlite-schema-and-seq.md): 5-table normalized schema (`projects`, `workspaces`, `turns`, `blocks`, `pending_permissions`) on `better-sqlite3` (WAL), ~250ms buffered streaming flushes, extensible `content_json` + `raw_payload_json`.
- [Chat State Port & Adaptation Strategy](issues/05-chat-state-port-strategy.md): Two-step 1:1 SolidJS v2 port of `session-store`, `token-batcher`, `create-virtual-list`, `message-timeline`, and `markdown` into `domains/chat/`, then adapt to active-only RAM + `seq` catch-up + `shared/lib/ws-client.ts`.

## Not yet specified

- Top-right non-blocking **Permission Queue** & **Resume All** toast UX details (exact actions, keyboard shortcuts, persistence/dismissal rules).
- Exact Electron preload / WebSocket auth & reconnect handshake.

## Out of scope

- **Antigravity (`agy`) harness adapter**: Deferred until after Mistral Vibe is working end-to-end.
- **Custom Sakti Code harness**: Future work beyond this map.
- **Repo-local `.sakti/` skills, commands, and agents loading**: Separate feature outside this map.
