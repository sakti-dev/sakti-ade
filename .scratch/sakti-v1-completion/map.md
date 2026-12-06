---
label: wayfinder:map
title: Sakti Code v1 End-to-End Workspace
---

## Destination

A complete, decision-locked architecture and UX specification (`.scratch/sakti-v1-completion/spec.md` ready for implementation tickets) for Sakti Code's v1 end-to-end workspace: live turn controls (`session/cancel`, ACP `configOptions`, `/compact`, **Resume All**), real **Projects** and **Plan**-delegated **Missions** (git worktrees via `@sakti-code/server` `/mcp`), **Antigravity (`agy`)** alongside `vibe-acp`, and real **Files** + **Standard Memory** / live context **Inspector**.

## Notes

- Canonical vocabulary: [GLOSSARY.md](../../GLOSSARY.md)
- Standing references & constraints:
  - [PRODUCT.md](../../PRODUCT.md), [DESIGN.md](../../DESIGN.md)
  - [0001-ade-owned-sqlite-history.md](../../docs/adr/0001-ade-owned-sqlite-history.md)
  - [0002-effect-server-websocket.md](../../docs/adr/0002-effect-server-websocket.md)
  - [.scratch/acp-runtime/map.md](../acp-runtime/map.md)
- Grilling discipline: For every ticket, inspect primary docs/code/ACP specs first ("grill with docs") before putting design questions to the user.
- Implementation hygiene baseline (carried into build execution, not a decision ticket): fix the 2 pre-existing failing collapsible unit tests (`collapsible-step.test.tsx`, `explore-step.test.tsx`) so full `apps/desktop` Vitest passes completely.

## Decisions so far

<!-- one line per closed ticket -->
- [Antigravity (`agy acp`) Dialect, Auth, & Capabilities](issues/01-antigravity-acp-dialect-research.md): Verified local `agy 1.5.22` capabilities (`session/resume`, `_meta.antigravity.systemPrompt.append`, omitted `mcpCapabilities`) and Orca's env sanitization, tool-field normalization, `configOptions`, and `elicitation` quirks ([research/antigravity-acp.md](research/antigravity-acp.md)).
- [Projects, Git Worktrees, and Plan MCP Delegation](issues/02-projects-worktrees-and-plan-mcp.md): SQLite Projects via native picker + non-blocking **Plan** onboarding & `.sakti/scripts.json` multi-runner tabs; **Plan**-only `/mcp` `create_mission` into `userData/worktrees/` (`specify` gate → `build` ↔ fresh-session `adversarial review` → **In Review**); deterministic merge (`git merge --abort` + single worktree conflict turn in **In Review**); Archive deletes worktree keeping branch + history.
- [Live Turn Controls, ACP Config Options, and Resume All](issues/03-live-turn-control-and-acp-config.md): `Enter` send/queue (`Shift+Enter` newline); graceful `session/cancel` Stop; server-owned queue + **Steer** (concurrent `promptSteers` vs `cancelForSteer`); live ACP `configOptions` (`model`/`thinking`/`mode`) replacing static profiles; `interrupted.summary` + `workspace.resume`; Orca-style `/compact` divider + `AcpContextTimeline` (`compactionUsageIsStale`).

## Not yet specified

- **Per-role Agent Profile Configuration**: Default `(harness, model, thinking, mode)` presets per agent role (`plan`, `build`, `review`, etc.) — authored/persisted configuration and how it interacts with per-workspace live `configOptions`.
- **Custom External MCP Registry**: Whether users can also register external HTTP/stdio MCP servers in Settings beyond `@sakti-code/server`'s built-in `/mcp` endpoint.

## Out of scope

- **Observational Memory**: Deferred beyond this map until how ACP agents consume automatically distilled observations is settled.
- **Custom Sakti Code Harness**: Future work beyond Mistral Vibe and Antigravity.
- **Standalone `sakti` CLI**: Excluded; **Plan** → **Mission** delegation and ADE agent tools go through `@sakti-code/server`'s HTTP `/mcp` endpoint.
