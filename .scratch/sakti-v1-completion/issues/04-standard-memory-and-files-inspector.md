---
id: 04-standard-memory-and-files-inspector
label: wayfinder:grilling
status: closed
blocked_by: []
---

# Standard Memory, Files Inspector, and Workspace Tabs

## Question

How should `@sakti-code/server` discover and serve **Standard Memory** (`AGENTS.md`, `.sakti/` skills/commands/rules) plus live ACP token/context accordions to the **Context** inspector pane (with **Observational Memory** explicitly deferred/marked disabled), and how should **Files** serve live workspace file trees (`Names` / `Contents`) and `git status` diffs to open file/diff **Tabs** scoped to the active **Workspace** `cwd`?

## Resolution

### 1. Live Workspace **Files** Pane (`Names`, `Contents`, & Git Status)

- Replace static `FILE_TREE` with workspace-scoped HTTP endpoints on `@sakti-code/server` executing inside the active **Workspace** `cwd`:
  - `GET /workspaces/:id/files/tree` & `Names` filter: indexed via `git ls-files` + non-ignored untracked files (`git status --porcelain`), keeping `.git` / `node_modules` / build artifacts excluded and attaching `M` / `A` / `U` / `D` git badges plus a compact **Changes** filter pill.
  - `GET /workspaces/:id/files/search?q=` (`Contents` mode): fast `rg --json` search returning grouped `{ path, line, column, preview }` matches that open directly to that file & line.
  - `GET /workspaces/:id/files/content` & `GET /workspaces/:id/files/diff`: serve safe workspace-contained file content and working-tree / `<baseBranch>..HEAD` diffs.
- Refresh tree & git status cleanly on ACP turn completion, file-mutating tool completion, and panel/tab focus without heavy recursive OS file watchers.

### 2. Read-Only File & Diff Workspace **Tabs** (Monaco-Ready Seam)

- Replace `"Preview for ... will appear here."` in `TabContent` with a read-only syntax-highlighted code viewer (`@velomark/code` / line-numbered view) plus an inline **File / Diff** toggle whenever the file has changes, and an **"Open in External Editor"** action.
- Encapsulate the viewer inside a clean `FileViewer` component seam so `monaco-editor` can replace the read-only surface cleanly post-v1 without touching server APIs or tab state.

### 3. **Context** Pane (**Standard Memory**, Discovered Instructions, & Live Usage)

- Replace static `STANDARD_PAYLOADS` / `OBSERVATIONAL_PAYLOADS` in `ContextView` with real data:
  - **Top Token Card**: Live ACP `usage_update` `{ used, size }` from `workspace.usage` plus an explicitly estimated segmented bar proportional to character share across discovered instructions vs conversation turns.
  - **`System` Accordions**: Real discovered repo/project instructions (`AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `.sakti/scripts.json`, `.agents/` or `.sakti/` skills/rules, active role brief/spec, and ACP `availableCommands`), expandable inline with an **"Open"** link into a File Tab.
  - **`History` Accordions**: Canonical SQLite `turns`/`blocks` (`user`, `tool`, `assistant`, `/compact` summary dividers) with estimated token share and expandable payload detail.

### 4. **Observational Memory** Disabled Surface

- Keep **Observational Memory** visible in **Settings → Memory Mode** as disabled (`Soon` badge) while locking runtime `memoryMode` to `"standard"` (and updating placeholder `inspector.test.tsx` assertions accordingly) so no dummy context bars are shown in v1.
