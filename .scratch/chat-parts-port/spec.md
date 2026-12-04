# Chat Parts & Timeline Port Spec

## Goal

Port the full `chat-area` timeline, thinking, tool-call, and explore-step rendering from `/home/eekrain/CODE/sakti-code/apps/desktop/src/components/chat-area` into `apps/desktop/src/domains/chat/` (SolidJS v2).

## Scope

1. **Tool Registry & Summary Rows**: `tools/store.tsx`, `tools/index.ts`, `tools/shared.ts`, `tools/tool-summary-row.tsx`, and `tools/registry/*`.
2. **Timeline Steps & Parts**: `timeline-grouping.ts`, `timeline-step.tsx`, `collapsible-step.tsx`, `thinking-helpers.ts`, `thinking-step.tsx`, `explore-step.tsx`, `message-part.tsx`, `timeline-renderer.tsx`.
3. **SessionTurn & MessageTimeline Wiring**: `session-turn.tsx`, `estimate-turn-height.ts`, `layout.ts`, and wiring `SessionTurn` into `MessageTimeline` with ported unit tests.
