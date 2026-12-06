---
id: 05-antigravity-agy-harness-adapter
label: wayfinder:grilling
status: open
blocked_by:
  - 01-antigravity-acp-dialect-research
  - 02-projects-worktrees-and-plan-mcp
  - 03-live-turn-control-and-acp-config
---

# Antigravity (`agy`) Adapter & Multi-Harness Switching

## Question

Informed by [Antigravity (`agy acp`) Dialect, Auth, & Capabilities](01-antigravity-acp-dialect-research.md), [Projects, Git Worktrees, and Plan MCP Delegation](02-projects-worktrees-and-plan-mcp.md), and [Live Turn Controls, ACP Config Options, and Resume All](03-live-turn-control-and-acp-config.md): how should `@sakti-code/server` model per-harness `AcpDialect` + `launchSpec` so **Antigravity (`agy`)** runs alongside `vibe-acp`, how does per-**Workspace** **Harness** selection (including **Plan** overriding Harness per **Mission**) and mid-Mission Harness switching work with ADR 0001 SQLite handoff, and how is `@sakti-code/server`'s `/mcp` server delivered cleanly to `agy`?
