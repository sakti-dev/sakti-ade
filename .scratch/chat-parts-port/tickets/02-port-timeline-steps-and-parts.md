---
id: 02-port-timeline-steps-and-parts
status: open
blocked_by:
  - 01-port-tool-registry-and-rows
spec: ../spec.md
---

# Port Timeline Steps, Grouping & MessagePart (SolidJS v2)

## Goal

Port `timeline-grouping.ts`, `timeline-step.tsx`, `collapsible-step.tsx`, `thinking-helpers.ts`, `thinking-step.tsx`, `explore-step.tsx`, `message-part.tsx`, and `timeline-renderer.tsx` into `apps/desktop/src/domains/chat/components/timeline/` and `parts/`.

## Acceptance Criteria

- Thinking blocks, explore batches, tool calls, and markdown text parts render with stable part-reference keys.
- Ported unit tests (`timeline-grouping.test.ts`, `timeline-renderer.test.tsx`, `thinking-step.test.tsx`, `explore-step.test.tsx`, `thinking-helpers.test.ts`, `message-part.test.ts`) pass.
