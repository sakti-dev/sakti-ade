---
id: 02-projects-onboarding-and-scripts
status: ready-for-agent
blocked_by: []
spec: ../spec.md
---

# 02: SQLite Projects, Folder Picker Onboarding, & Script Runner Tabs

**What to build:** Replace hardcoded `DEFAULT_PROJECTS` and `SEED_MISSIONS` with real SQLite-backed **Projects** registered via a native Electron folder picker `+` button in `ProjectDock` (auto-creating each project's pinned **Plan** workspace), show a non-blocking **"Run Project Onboarding"** banner when a project lacks git commits / `AGENTS.md` / `.sakti/`, and render declarative `.sakti/scripts.json` entries in a workspace-scoped **Run** menu that launches independent Start/Stop/Restart script **Tabs** running inside the active **Workspace** directory (`cwd`).

**Blocked by:** None (can start immediately; runs in parallel with Ticket 01)

**Status:** ready-for-agent

- [ ] SQLite `projects` table and HTTP CRUD endpoints (`GET /projects`, `POST /projects`, `DELETE /projects/:id`) persist registered projects and automatically create `<projectId>:plan` (`kind: "plan"`, `worktreePath: rootPath`).
- [ ] Clicking `+` in `ProjectDock` invokes Electron `dialog.showOpenDialog({ properties: ["openDirectory"] })` via typed preload IPC, registers non-git or fresh folders without blocking, and switches to the new project's **Plan** workspace.
- [ ] Selecting a **Plan** workspace whose root lacks git commits, `AGENTS.md`, or `.sakti/` displays a non-blocking **"Run Project Onboarding"** card/action that prompts **Plan** to initialize git, author `AGENTS.md`, and scaffold `.sakti/scripts.json`.
- [ ] Reading `.sakti/scripts.json` in the active **Workspace** `cwd` populates a compact **Run** menu in the center tab bar supporting multiple named scripts (e.g., `server`, `web`, `check`).
- [ ] Launching a script opens a workspace-scoped process **Tab** (persisting across tab switches within that workspace, with live output stream and Start / Stop / Restart controls running in `workspace.worktreePath`, tearing down cleanly on workspace archive/delete or app exit).
- [ ] Server HTTP/process and desktop UI tests cover project CRUD, onboarding prompt trigger on uninitialized folders, and multi-runner independent script lifecycle.
