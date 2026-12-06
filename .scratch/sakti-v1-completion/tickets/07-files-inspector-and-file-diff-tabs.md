---
id: 07-files-inspector-and-file-diff-tabs
status: ready-for-agent
blocked_by:
  - 02-projects-onboarding-and-scripts
spec: ../spec.md
---

# 07: Live Files Inspector (`Names`, `Contents`, Git Status) & Read-Only File/Diff Tabs

**What to build:** Replace the static `FILE_TREE` and `"Preview for ... will appear here."` placeholder with real workspace-scoped **Files** inspection and **Tabs**: `@sakti-code/server` serves file trees (`git ls-files` + untracked non-ignored files with `git status` badges), fast ripgrep content search (`Contents` mode), and file/diff reads inside the active **Workspace** `cwd`; `FilesPane` provides `Names` / `Contents` + **Changes** filtering; and `TabContent` renders read-only syntax-highlighted code + unified diff **Tabs** behind a clean `FileViewer` seam prepared for post-v1 Monaco integration plus **"Open in External Editor"**.

**Blocked by:** `02: SQLite Projects, Folder Picker Onboarding, & Script Runner Tabs` _(can run in parallel with Tickets 04–06)_

**Status:** ready-for-agent

- [ ] `@sakti-code/server` exposes path-contained HTTP routes scoped to the active workspace's `worktreePath`: `GET /workspaces/:id/files/tree` (`git ls-files` + untracked non-ignored files + `git status` `M`/`A`/`U`/`D` flags), `GET /workspaces/:id/files/search?q=` (`rg --json` line matches), `GET /workspaces/:id/files/content`, and `GET /workspaces/:id/files/diff` (working tree and `<baseBranch>..HEAD`).
- [ ] `FilesPane` restores the prototype **`Names` / `Contents`** segmented switch plus a compact **Changes** filter pill; clicking a file or `Contents` search match opens (or focuses) the workspace-scoped File Tab and scrolls to matched line when applicable.
- [ ] Tree & git status refresh automatically on ACP turn end, file-mutating tool completion, and panel/tab focus without recursive OS file-watcher overhead.
- [ ] `TabContent` replaces its static placeholder with a read-only syntax-highlighted `FileViewer` component (`@velomark/code` / line-numbered viewer) with a **File / Diff** toggle whenever changes exist and an **"Open in External Editor"** button via typed Electron preload IPC.
- [ ] Server HTTP/security tests (verifying path-traversal rejection and git worktree scoping) and desktop UI tests (`FilesPane`, `WorkspaceTabs`, `TabContent`) pass cleanly.
