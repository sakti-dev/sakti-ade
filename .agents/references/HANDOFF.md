# Handoff

## Completed

- Initialized Turborepo + `pnpm` + **Electron** + **SolidJS v2** (`2.0.4`, `@solidjs/web`, `@solidjs/router@2.0.1`, `@solidjs/vite-plugin@3.0.0`) + **TailwindCSS v4** + **Vitest** (`@solidjs/testing-library@1.0.0-rc.2`).
- Configured **Vite+ (`vp`)** and **Ultracite v8** (`oxlint` + `oxfmt`) with DDD folder structure (`src/domains/<domain>/`) and colocated `__tests__/`.
- Locked ubiquitous language in [GLOSSARY.md](GLOSSARY.md) and updated [AGENTS.md](AGENTS.md) with **Orchestration Routing Rules** (`orca-ide`, `--agent mistral-vibe`).
- Implemented all 6 desktop-UI tracer tickets (app shell, workspace sidebar, settings/inspector context, workspace-scoped tabs, chat view shell, inspector files/tabs) plus ui-sdk popover animations, sidebar polish, and session persistence.
- Charted the **ACP Runtime** Wayfinder map ([.scratch/acp-runtime/map.md](.scratch/acp-runtime/map.md)), published [spec.md](.scratch/acp-runtime/spec.md) and 6 tickets in [.scratch/acp-runtime/tickets/](.scratch/acp-runtime/tickets/).
- Locked ADRs: [0001 ADE-owned SQLite history](docs/adr/0001-ade-owned-sqlite-history.md), [0002 Effect server WebSocket](docs/adr/0002-effect-server-websocket.md).
- **ACP Ticket 01 done**: `vendor/velomark` git submodule (sakti-dev/velomark, `pnpm-workspace.yaml` wired), `@velomark/*` migrated to SolidJS v2 and bumped to `2.0.0` (peer `solid-js ^2.0.0` / `@solidjs/web ^2.0.4`). All 258 velomark tests pass; `vp check` clean. Velomark commits are **local only — push `sakti-dev/velomark` when ready**.
- **ACP Ticket 02 done**: new workspace package `packages/server` (`@sakti-code/server`, built with `vp pack`): Effect **4.2.0** runtime (`Context.Service` class-style keys, data-first combinators + `.pipe(dual)`, `Scope.provide`/`forkIn`, `effect/process` `ChildProcessSpawner`), Drizzle + `better-sqlite3` (WAL) with the 5-table schema in `src/db/`, `HistoryStore` (250 ms buffered flush, in-memory per-workspace seq cursor), `ChatHub` (turn fibers forked onto the hub scope via `forkIn`), real HTTP (`GET /health`, `GET /workspaces/:id/turns?beforeSeq=&limit=`, token via query or `Bearer`) + WS (`/ws?token=`, handshake happens on `socket.reader` acquisition — must be synchronous in the handler!), mock ACP harness (`src/harness/mock-acp-harness.ts`, bundled to `dist/harness/`), Electron main + preload handoff (`startRuntimeAsync`, `additionalArguments`, `window.saktiRuntime`). E2E vitest drives real HTTP + real `WebSocket` against temp SQLite.

## Next Step (in a fresh Orca session with `ORCA_TERMINAL_HANDLE`)

1. Implement ACP runtime ticket **03** — port chat state (`session-store`, `token-batcher`, virtual list, message timeline) from `/home/eekrain/CODE/sakti-code` 1:1 into SolidJS v2 under `apps/desktop/src/domains/chat/` ([.scratch/acp-runtime/tickets/03-port-chat-state-solid-v2.md](.scratch/acp-runtime/tickets/03-port-chat-state-solid-v2.md), unblocked). Then **05** (vibe-acp adapter), **04** (wire chat WS), **06** (permission/resume queues).
2. Per ticket: flip `status: done` in the ticket file inside the implementing commit; append closed decision tickets to the map.
3. Known quirks:
   - `vibe-acp` fails at import on this machine (`AcpMcpServer` import error in `agent-client-protocol` 0.10.1) — relevant for ticket 05 live testing.
   - `vendor/velomark` standalone `pnpm install` fails (upstream dep rot: its lockfile pins `vite-plus@1.9.0` needing unpublished `@vitest/utils@5.1.2`, and `@shikijs/types@4.6.0` doesn't exist). Tests must run via the parent workspace (`pnpm -w run test`), which passes 7/7.
   - Effect 4.2.0 API notes: `Schema.TaggedError` (not `TaggedErrorClass`), `Context.Service<Self, Shape>()("id")` two-stage call for class keys, `Effect.exit` tags are `"Success" | "Failure"`, `Effect.match` handlers are pure (use `matchEffect` for effectful branches), no `Effect.pipe`/`Effect.either`, `Scope.provide(scope)`, `Effect.forkIn(scope)`.
   - Repo-wide `pnpm -w run check` (vp check) flags ~117 pre-existing formatting drifts — per-package `vp check` is clean; treat repo-wide fix as a separate chore, not per-ticket.
