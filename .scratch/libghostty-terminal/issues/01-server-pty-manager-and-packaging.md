# 01: `node-pty` PTY Manager, WebSocket I/O & Electron Native Packaging

**What to build:** Add interactive `node-pty` terminal session management to `@sakti-code/server` (workspace-scoped PTY lifecycle, bounded scrollback ring buffer for rehydration, HTTP list/create/kill routes, WebSocket `terminal.input` / `terminal.resize` / `terminal.output` / `terminal.status` streaming, and workspace teardown cleanup) along with `node-pty` Electron ABI rebuild and `asarUnpack` configuration in `apps/desktop`.

**Blocked by:** None (can start immediately)

**Status:** ready-for-agent

- [ ] `node-pty` added to `packages/server` and configured for Electron native ABI / `asarUnpack` in `apps/desktop/electron-builder.yml` (with graceful error reporting if native binding is unavailable).
- [ ] `TerminalManager` Effect service in `packages/server` manages per-`workspaceId` PTYs (`shell` and named `script` kinds), captures bounded scrollback, and tears down PTYs on workspace archive/delete and runtime shutdown.
- [ ] HTTP routes (`GET /workspaces/:id/terminals`, `POST /workspaces/:id/terminals`, `DELETE /terminals/:id`) return terminal metadata + scrollback snapshot for rehydration.
- [ ] WebSocket protocol handles client `terminal.input` / `terminal.resize` and broadcasts `terminal.output` / `terminal.status` events.
- [ ] Server tests verify PTY spawn, scrollback replay on reattach, input/resize, exit status, and `killWorkspace` cleanup.
