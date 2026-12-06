---
id: 04-plan-mcp-worktrees-and-mission-lifecycle
status: ready-for-agent
blocked_by:
  - 02-projects-onboarding-and-scripts
spec: ../spec.md
---

# 04: Plan HTTP `/mcp`, Managed Git Worktrees, & Mission Lifecycle

**What to build:** Add an authenticated Streamable HTTP `/mcp` server on `@sakti-code/server` scoped strictly by workspace role (**Plan**: `create_mission`, `list_missions`, `get_mission`; **Mission**: `transition_mission`), allocate isolated git worktrees under `<userData>/worktrees/` with symlinked dependency dirs, and drive the full **Mission** lifecycle: **Todo** (`specify` + **Approve to Build** gate) → **In Progress** (`build` ↔ fresh-session `adversarial review`) → **In Review** → **Complete & Merge** (with `git merge --abort` + single worktree conflict turn in **In Review**), **Mark Done**, and **Archive** cleanup.

**Blocked by:** `02: SQLite Projects, Folder Picker Onboarding, & Script Runner Tabs`

**Status:** ready-for-agent

- [ ] `@sakti-code/server` exposes Streamable HTTP `/mcp` (`x-sakti-token` + `x-sakti-workspace-id`), handles `initialize`, `notifications/initialized`, `tools/list`, `tools/call`, and returns `-32601` gracefully for `server/discover`; `/mcp` entries are passed in ACP `session/new` (`mcpServers`).
- [ ] `tools/list` and `tools/call` strictly enforce workspace role: `kind === "plan"` receives only `create_mission`, `list_missions`, `get_mission`; `kind === "mission"` receives only `transition_mission`.
- [ ] `create_mission({ name, goal, harnessId? })` validates git repo + `HEAD` exists, creates `<userData>/worktrees/<projectId>/<missionSlug>` on `sakti/<missionSlug>` (auto-suffixing `-2`, `-3`), symlinks present ignored top-level dependency dirs (`node_modules`, `.venv`, `target`), persists the **Mission** (`status: "todo"`, `phase: "specify"`), and immediately triggers its `specify` turn in parallel.
- [ ] Calling `transition_mission({ to: "build", specSummary, branchName? })` records `specSummary` and pauses at an inline **Approve to Build** card in chat before advancing to `in_progress` (`build`).
- [ ] Calling `transition_mission({ to: "review" })` runs **Adversarial Review** in a fresh, zero-history ACP session supplied only with `specSummary`, `git diff <baseBranch>..HEAD`, and `worktreePath`, returning issues to `build` (bounded retry cap, e.g., 3 rounds) or advancing to `in_review`.
- [ ] **Complete & Merge** (`in_review` → `done`) checks clean root tree and executes `git merge --no-ff`; on failure/conflict it immediately runs `git merge --abort` on `main`, keeps status **`in_review`**, and triggers a single conflict-fix turn inside the Mission worktree before retry. **Mark Done without merging** and **Archive** (`git worktree remove`, preserving branch & SQLite transcript) also work cleanly.
- [ ] Server E2E tests verify `/mcp` role isolation, real git worktree creation & symlinking, fresh-session review invocation, clean merge vs conflict abort + recovery turn, and Archive worktree removal.
