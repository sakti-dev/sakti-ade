# 02: `libghostty-vt` Browser Adapter, Vendored WASM & Bottom Terminal Drawer (`Ctrl + `` `)

**What to build:** Port `/tmp/t3code`'s framework-agnostic `libghostty-vt` WASM adapter (`runtime.ts`, `core.ts`, `renderer.ts`, `surface.ts`, `keyCodes.ts`, `vendor/*.wasm`, and Nerd Font symbols) into `apps/desktop/src/domains/terminal/`, build `TerminalStore` with per-`workspaceId` rehydration (open/closed state, height, active terminal tab, and scrollback replay), and render the resizable multi-tab bottom `TerminalDrawer` in `Home` toggled by `Ctrl + `` `.

**Blocked by:** 01 (`node-pty` PTY Manager, WebSocket I/O & Electron Native Packaging)

**Status:** ready-for-agent

- [ ] `libghostty-vt` adapter, `vendor/libghostty-vt.wasm`, `vendor/ghostty-write-pty.wasm`, and Nerd Font assets are vendored under `apps/desktop/src/domains/terminal/ghostty/` and bundled cleanly by Vite.
- [ ] `TerminalStore` persists per-`workspaceId` drawer open/closed, height, and active tab ID in `localStorage`, rehydrates live terminals + scrollback when switching between Plan and Mission worktrees, and only auto-spawns `$SHELL` when opening an empty drawer.
- [ ] `TerminalDrawer` renders below `TabContent` in `Home` (center-column width) with a draggable top resize handle, VS Code-style right-side terminal tab list (`+` new shell, switch, kill/trash, close), and `Ctrl + `` ` global toggle shortcut.
- [ ] Desktop tests verify `Ctrl + `` ` toggle, auto-spawn on empty open, workspace switch rehydration, and multi-tab create/switch/close.
