---
id: 03-port-chat-state-solid-v2
status: open
blocked_by:
  - 01-velomark-solid-v2
spec: ../spec.md
---

# Port Chat Store, TokenBatcher & Virtualized MessageTimeline (SolidJS v2)

## Goal

Perform a 1:1 SolidJS v2 port of `session-store.ts`, `token-batcher.ts`, `create-virtual-list.ts`, `message-timeline.tsx`, and `markdown.tsx` from `/home/eekrain/CODE/sakti-code` into `apps/desktop/src/domains/chat/`.

## Acceptance Criteria

- `session-store` preserves `Turn` (`userMessage`, `intermediates`, `summary`), `msgLocation` O(1) lookup, and `produce()` in-place mutations.
- `token-batcher` buffers text deltas per `messageId` and flushes once per microtask.
- `message-timeline` uses `createVirtualList<Turn>` and primitive-key `<For each={visibleKeys()}>` so settled `Velomark` blocks never re-render.
- `vitest` + `@solidjs/testing-library` tests verify streaming deltas and stable block references.
