# 03: Unified `.agents/scripts.json` PTY Execution & Bidirectional `ScriptsAccordion` Sync

**What to build:** Back `ScriptRunner` on `@sakti-code/server` with `TerminalManager` (`node-pty`) so `.agents/scripts.json` entries run in named interactive PTY terminals (e.g. `dev`), sync `Ctrl + C` / exit status bidirectionally with `ScriptsAccordion`, and replace the top-tab `ScriptRunnerView` with opening/focusing the script's named terminal in the bottom drawer.

**Blocked by:** 01 (`node-pty` PTY Manager, WebSocket I/O & Electron Native Packaging), 02 (`libghostty-vt` Browser Adapter, Vendored WASM & Bottom Terminal Drawer (`Ctrl + `` `))

**Status:** ready-for-agent

- [ ] `ScriptRunner` spawns/reuses a named `"script"` PTY in `TerminalManager` (`sh -c <command>` / `cmd /c <command>`) and maps PTY exit (`Ctrl + C`, normal exit, restart, stop) to `script.status` and `listScripts` state.
- [ ] Clicking **Run** (▶) in `ScriptsAccordion` starts the named script terminal quietly in the background; clicking the script row opens the bottom terminal drawer and focuses that named terminal tab.
- [ ] Pressing `Ctrl + C` or exiting inside the script's terminal tab immediately updates `ScriptsAccordion` (`Running` → idle / `Exit N`).
- [ ] `ScriptRunnerView` is retired from `TabContent` / `tabs-store` and replaced by the terminal drawer focus flow, with updated server and desktop tests passing.
