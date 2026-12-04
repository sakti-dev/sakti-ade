# Handoff

## Completed

- Initialized Turborepo + `pnpm` + **Electron** + **SolidJS v2** (`2.0.4`, `@solidjs/web`, `@solidjs/router@2.0.1`, `@solidjs/vite-plugin@3.0.0`) + **TailwindCSS v4** + **Vitest** (`@solidjs/testing-library@1.0.0-rc.2`).
- Configured **Vite+ (`vp`)** and **Ultracite v8** (`oxlint` + `oxfmt`) with DDD folder structure (`src/domains/<domain>/`) and colocated `__tests__/`.
- Locked ubiquitous language in [GLOSSARY.md](GLOSSARY.md) and updated [AGENTS.md](AGENTS.md) with **Orchestration Routing Rules** (`orca-ide`, `--agent mistral-vibe`).
- Implemented all 6 desktop-UI tracer tickets (app shell, workspace sidebar, settings/inspector context, workspace-scoped tabs, chat view shell, inspector files/tabs) plus ui-sdk popover animations, sidebar polish, and session persistence.
- Charted the **ACP Runtime** Wayfinder map ([.scratch/acp-runtime/map.md](.scratch/acp-runtime/map.md)), published [spec.md](.scratch/acp-runtime/spec.md) and 6 tickets in [.scratch/acp-runtime/tickets/](.scratch/acp-runtime/tickets/).
- Locked ADRs: [0001 ADE-owned SQLite history](docs/adr/0001-ade-owned-sqlite-history.md), [0002 Effect server WebSocket](docs/adr/0002-effect-server-websocket.md).
- **ACP Ticket 01 done**: `vendor/velomark` git submodule (sakti-dev/velomark, `pnpm-workspace.yaml` wired), `@velomark/*` migrated to SolidJS v2 and bumped to `2.0.0` (peer `solid-js ^2.0.0` / `@solidjs/web ^2.0.4`). All 258 velomark tests pass; `vp check` clean. Velomark commits are **local only — push `sakti-dev/velomark` when ready**.

## Next Step (in a fresh Orca session with `ORCA_TERMINAL_HANDLE`)

1. Implement ACP runtime ticket **02** — Effect v4 HTTP/WS server + Drizzle (`better-sqlite3` WAL) 5-table schema + Electron preload `{ httpUrl, wsUrl, token }` handoff + mock ACP stdio harness, verified end-to-end in vitest ([.scratch/acp-runtime/tickets/02-effect-server-sqlite-tracer.md](.scratch/acp-runtime/tickets/02-effect-server-sqlite-tracer.md)).
2. Then **03** (port chat state, blocked by 01 ✓), **05** (vibe-acp adapter, blocked by 02), **04** (wire chat WS, blocked by 02+03), **06** (permission/resume queues, blocked by 04+05).
3. Per ticket: flip `status: done` in the ticket file inside the implementing commit; append closed decision tickets to the map.
4. Known quirk: `vibe-acp` currently fails at import on this machine (`AcpMcpServer` import error in `agent-client-protocol` 0.10.1) — relevant for ticket 05 live testing.
