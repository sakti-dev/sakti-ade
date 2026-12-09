# 04: Desktop Orchestrator Todos Progress on Work Slice Cards

**What to build:** The desktop Orchestrator view renders each **Work Slice**'s live **Todos** checklist and completion progress from `OrchestratorNodeDto.todos` so users can monitor step-by-step **Worker** progress in real time.

**Blocked by:** 03: Work Slice Todos Persistence, update_todos MCP Tool & Snapshot

**Status:** ready-for-agent

- [ ] Desktop Orchestrator node card renders `node.todos` (completed/total summary and step statuses `pending`, `in_progress`, `completed`) when present, with zero clutter when `todos` is absent or empty.
- [ ] Verified with Solid component tests in `apps/desktop/src/domains/workspace/__tests__/`.
