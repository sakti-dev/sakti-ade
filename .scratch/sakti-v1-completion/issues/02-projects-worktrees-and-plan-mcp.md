---
id: 02-projects-worktrees-and-plan-mcp
label: wayfinder:grilling
status: closed
blocked_by: []
---

# Projects, Git Worktrees, and Plan MCP Delegation

## Question

How should **Projects** be registered via Electron, persisted in SQLite, and switched in the sidebar dock; what is the exact `/mcp` HTTP tool contract on `@sakti-code/server` (`create_mission`, `list_missions`, `get_mission`, etc.) for **Plan** to spawn **Missions** into `userData/worktrees/<project>/<mission>` git worktrees; and what status transitions (`Todo` → `In Progress` → `In Review` → `Done` / `Archived`), parallel execution rules, and UI controls govern a **Mission**?

## Resolution

### 1. Projects & Onboarding (`Project` → `Plan`)
- **Persistence & UI**: Replace static `DEFAULT_PROJECTS` / `SEED_MISSIONS` with SQLite-backed CRUD (`GET /projects`, `POST /projects`, `DELETE /projects/:id`). Add a `+` button to `ProjectDock` opening Electron's `dialog.showOpenDialog` to register local folders and auto-create each project's pinned **Plan** workspace (`id: "<projectId>:plan"`, `cwd: rootPath`).
- **Project Onboarding**: Non-git or uninitialized folders are accepted on registration. When a project lacks a git commit, `AGENTS.md`, or `.sakti/`, **Plan** displays a non-blocking **"Run Project Onboarding"** prompt/action asking **Plan** to initialize git (`git init` + initial commit if needed) and author `AGENTS.md`, quality rules, and declarative `.sakti/scripts.json`.
- **Workspace-scoped Script Runners**: `.sakti/scripts.json` entries (supporting multiple named scripts in a monorepo, e.g., `server`, `web`, `check`) render in a compact **Run** dropdown in the workspace tab bar; each launches independently into its own process + workspace-scoped **Tab** (Start / Stop / Restart) running in the active **Workspace** `cwd`.

### 2. Plan `/mcp` Delegation & Git Worktrees
- **`/mcp` on `@sakti-code/server`**: Expose built-in HTTP `/mcp` tools (`create_mission`, `list_missions`, `get_mission`) **strictly to `kind === "plan"` sessions** (`kind === "mission"` sessions only receive `transition_mission`).
- **Mission Creation**: Calling `create_mission({ name, goal, harnessId? })` validates that `project.rootPath` is a git repo with at least one commit (returning a structured error telling **Plan** to onboard/init git if not), respects the active permission mode (no second gate card inside **Plan**), persists `goal` + `workspaces` row (`status: "todo"`, phase `"specify"`), allocates `<userData>/worktrees/<projectId>/<missionSlug>` on branch `sakti/<missionSlug>` (auto-suffixed `-2`, `-3` on collision) branched from `HEAD`, symlinks top-level ignored dependency dirs (`node_modules`, `.venv`, `target`, etc.), and immediately begins the Mission's `specify` turn in parallel.

### 3. Mission Lifecycle Phases (`Todo` → `In Progress` → `In Review` → `Done` / `Archived`)
- **Todo (`specify`)**: Interactive alignment (`grill-with-docs`) between the user and the Mission agent using the minimal `goal` brief from **Plan**. Calling `/mcp` `transition_mission({ to: "build", specSummary, branchName? })` pauses cleanly at an inline **Approve to Build** gate card before moving to **In Progress**.
- **In Progress (`build` ↔ `adversarial review`)**: On `build` signaling done (`transition_mission({ to: "review" })`), `@sakti-code/server` launches an automated **adversarial review** in a **fresh, zero-history ACP session** supplied only with the agreed spec, `git diff <base>..HEAD`, and workspace `cwd`. Issues loop back into the Mission's `build` session (bounded retry cap, e.g. 3 rounds); a clean pass advances the Mission to **In Review**.
- **In Review (human review) → Done / Merge**: Moving **In Review** → **Done** via **Complete & Merge** runs a deterministic dirty-tree check + `git merge --no-ff <missionBranch>` on `project.rootPath`, removing the worktree on success (also offering **Mark Done without merging** for external PRs). On any merge conflict/failure, the server runs `git merge --abort` so `main` stays pristine, keeps the Mission in **In Review** (no `In Progress` re-loop), and runs a single conflict-resolution turn inside the Mission worktree to integrate `<baseBranch>`, fix conflicts, and verify checks before retrying merge.
- **Archive**: Removes only the worktree (`git worktree remove`) while preserving the `sakti/<missionSlug>` branch and read-only SQLite chat transcript.

