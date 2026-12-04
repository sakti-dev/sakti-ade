---
id: 03-port-session-turn-and-wire-timeline
status: open
blocked_by:
  - 02-port-timeline-steps-and-parts
spec: ../spec.md
---

# Port SessionTurn & Wire into MessageTimeline

## Goal

Port `session-turn.tsx`, `estimate-turn-height.ts`, and `layout.ts`, and wire `SessionTurn` into `MessageTimeline` so `userMessage`, `intermediates`, `thinking`, `tool_call`, and `summary` render identically to the old codebase.

## Acceptance Criteria

- `MessageTimeline` renders `<SessionTurn>` for each visible turn.
- `vp run --filter './apps/desktop' typecheck` and `vp run --filter './apps/desktop' test` pass.
