# Libghostty Terminal & Unified Scripts Spec

## Problem Statement

Sakti Code currently has no interactive terminal in the desktop app, and `.agents/scripts.json` scripts run as non-interactive background `ChildProcess` streams inside a read-only top tab (`ScriptRunnerView`). Users cannot open a shell in the active Plan or Mission worktree, cannot interact with prompts or press `Ctrl + C` on running scripts, and cannot keep workspace-scoped terminal sessions alive while switching between Plan and Mission worktrees.

## Solution

Add a collapsible, resizable bottom terminal drawer inside the center column (`Home`), toggled via `Ctrl + `` `, powered by `libghostty-vt` WASM (ported from `/tmp/t3code`'s framework-agnostic browser adapter) and `node-pty` on `@sakti-code/server`. Unify `.agents/scripts.json` execution onto the same `node-pty` terminal manager so each script runs in a named interactive terminal tab inside the drawer and syncs its running/exited status bidirectionally with `ScriptsAccordion` in the right Inspector.

## User Stories

1. As a developer, I want to press `Ctrl + `` ` anywhere in the workspace to toggle a bottom terminal drawer spanning the center column, so that I can run shell commands without leaving the app or losing my chat/file view.
2. As a developer, I want the drawer to work whether I am viewing the **Chat** tab or a file/spec tab in the center pane, so that the terminal stays accessible across all center tabs.
3. As a developer, I want to drag the top border of the terminal drawer to resize its height, so that I can see more output or more chat as needed.
4. As a developer, I want opening an empty drawer via `Ctrl + `` ` to automatically spawn my default `$SHELL` in the active workspace's working directory (`cwd`), so that I get an immediate prompt without extra clicks.
5. As a developer, I want each workspace (`Plan` on main and each `Mission` worktree) to have its own isolated terminal sessions in its own `cwd`, so that commands never run in the wrong worktree.
6. As a developer, I want live PTY sessions and their scrollback buffers to stay alive in the background when I toggle the drawer closed with `Ctrl + `` ` or switch between workspaces, so that dev servers and shell state are preserved.
7. As a developer, I want switching back to a workspace to rehydrate its drawer open/closed state, height, active terminal tab, and buffered scrollback into `libghostty-vt`, so that I pick up right where I left off.
8. As a developer, I want a VS Code-style multi-tab list in the terminal drawer (`+` to add a shell, click to switch, trash/close to kill the PTY), so that I can run multiple shells or scripts per workspace.
9. As a developer, I want high-fidelity terminal rendering (truecolor, Nerd Font glyphs, IME, copy/paste, links, mouse/scrollback) via `libghostty-vt` WASM without xterm overhead, so that modern CLI tools render crisply.
10. As a developer, I want `.agents/scripts.json` commands (`dev`, `test`, `check`, etc.) to execute inside named `node-pty` terminals (e.g. `dev`), so that I can press `Ctrl + C` or answer interactive prompts directly in the terminal.
11. As a developer, I want pressing `Ctrl + C` or exiting a script inside its terminal to immediately update the script's status in `ScriptsAccordion`, so that the Inspector always reflects truth.
12. As a developer, I want clicking **Run** (▶) in `ScriptsAccordion` to start the script quietly in the background without stealing focus, while clicking the script row opens the terminal drawer to that named terminal, so that background tasks stay unobtrusive yet inspectable.
13. As a developer, I want workspace/worktree deletion or archiving to tear down that workspace's PTYs cleanly, so that orphaned shells/processes never leak.

## Implementation Decisions

- **Drawer placement & shortcut:** Mount the terminal drawer at the bottom of `Home` in the center column (below `TabContent`), spanning the full center width. Bind `Ctrl + `` ` globally in the workspace shell to toggle open/closed (focusing the active `libghostty` surface on open, and returning focus cleanly on close). Persist per-`workspaceId` drawer open state, height, and active terminal ID in `localStorage`.
- **`libghostty-vt` browser adapter:** Port `/tmp/t3code`'s framework-agnostic `ghostty/` modules (`runtime.ts`, `core.ts`, `renderer.ts`, `surface.ts`, `keyCodes.ts`), prebuilt `vendor/libghostty-vt.wasm` + `vendor/ghostty-write-pty.wasm`, and `fonts/` Nerd Font symbols into a `terminal` domain in `@sakti-code/desktop` without requiring Zig at build time. Keep Canvas 2D rendering outside SolidJS reactive tracking loops.
- **Server PTY management (`node-pty`):** Add a `TerminalManager` service in `@sakti-code/server` (Effect Layer) backed by `node-pty`. Each terminal owns a PTY handle, `workspaceId`, `kind` (`"shell" | "script"`), `name`, `cwd`, `status` (`"running" | "exited"`), `exitCode`, and a bounded scrollback ring buffer for rehydration.
- **Protocol & Transport:** Expose workspace-scoped HTTP endpoints (`GET /workspaces/:id/terminals`, `POST /workspaces/:id/terminals`, `DELETE /terminals/:id`) plus WebSocket frames (`terminal.input`, `terminal.resize`, `terminal.output`, `terminal.status`) for low-latency bidirectional streaming.
- **Unified Script Execution:** Back `ScriptRunner` with `TerminalManager` so starting a `.agents/scripts.json` script spawns/reuses a named `"script"` PTY (`script:<workspaceId>:<name>`) running `sh -c <command>` (or `cmd /c` on Windows). PTY exit/output drives `script.status` / `script.output` events and `ScriptsAccordion` state. Retire `ScriptRunnerView` from top-level `TabContent`.
- **Electron Packaging:** Add `node-pty` to `@sakti-code/server` and configure `@electron/rebuild` / `electron-builder` `asarUnpack` in `apps/desktop` so `pty.node` loads in both Vite dev and packaged Electron builds.

## Testing Decisions

- **Server PTY & Script Unification:** Test `TerminalManager` and unified `ScriptRunner` at the HTTP + WebSocket server seam (using a real or injectable PTY adapter in unit tests, and verifying scrollback replay, resize, input, `Ctrl + C` / exit status propagation to `listScripts`, and `killWorkspace` teardown).
- **Desktop Terminal Store & Drawer:** Test `TerminalStore` rehydration across `workspaceId` switches, `Ctrl + `` ` keyboard shortcut toggling, multi-tab creation/switching/closing, and `ScriptsAccordion` click-to-open-drawer + status sync using `@solidjs/testing-library` with mocked server API/WS and stubbed `GhosttyTerminalSurface` in JSDOM.
- **Native Build Smoke Check:** Verify `pnpm build && pnpm typecheck` and `node-pty` loadability in Node/Electron.

## Out of Scope

- Split terminal panes inside a single tab (v1 uses single-pane multi-tab).
- Persistent terminal history across full app restarts (rehydration covers workspace switches and drawer toggles during the running session).
- Custom terminal theme/font settings UI (uses Sakti Code's dark palette tokens by default).

## Further Notes

- Follow ADR 0002 (Effect server + WebSocket) and `AGENTS.md` DDD domain organization (`apps/desktop/src/domains/terminal/`).
