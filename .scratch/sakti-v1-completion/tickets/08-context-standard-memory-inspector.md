---
id: 08-context-standard-memory-inspector
status: ready-for-agent
blocked_by:
  - 03-live-acp-config-and-compact
  - 07-files-inspector-and-file-diff-tabs
spec: ../spec.md
---

# 08: Live Context Inspector (**Standard Memory**) & Observational Memory Disabled Surface

**What to build:** Replace hardcoded `STANDARD_PAYLOADS` / `OBSERVATIONAL_PAYLOADS` in **Context** (`ContextView`) with real workspace context data: live ACP token usage from `workspace.usage` (`used / size`) with proportionally estimated breakdown segments, real discovered workspace instruction & capability accordions (`AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `.sakti/scripts.json`, `.sakti/` / `.agents/` skills & rules, active Sakti role brief/spec, and ACP `availableCommands`) opening directly into File **Tabs**, canonical SQLite turn/block accordions, and explicit disabling of **Observational Memory** (`Soon`) in Settings alongside updated inspector tests.

**Blocked by:**

- `03: Live ACP configOptions, Context Usage Timeline, & /compact`
- `07: Live Files Inspector (Names, Contents, Git Status) & Read-Only File/Diff Tabs`

**Status:** ready-for-agent

- [ ] `@sakti-code/server` exposes `GET /workspaces/:id/context` returning discovered workspace instruction files (`AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `.sakti/scripts.json`, `.sakti/` / `.agents/` rules & skills), the active Sakti role prompt/spec summary, ACP `availableCommands`, and canonical turn character sizes from SQLite.
- [ ] `ContextView` renders the **Standard Memory** card from live ACP `workspace.usage` (`used / size`), displaying clearly labeled proportionally estimated segments across System instructions vs History turns.
- [ ] **`System`** accordions display real discovered files, role prompt/spec, and ACP commands with inline preview expansion and an **"Open"** button navigating into a File **Tab**.
- [ ] **`History`** accordions render real SQLite turns (`user`, `tool`, `assistant`, and `/compact` summary dividers) with proportional sizes and expandable payloads.
- [ ] **Observational Memory** in Settings (**General** tab / `settings-store`) is rendered disabled with a `Soon` badge while active `memoryMode` stays locked to `"standard"`, removing all fake `OBSERVATIONAL_PAYLOADS` dummy numbers and updating `inspector.test.tsx` cleanly.
- [ ] Server context discovery tests and desktop `ContextView` / `Inspector` tests pass end-to-end.
