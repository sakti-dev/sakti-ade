---
id: 05-chat-state-port-strategy
label: wayfinder:grilling
status: closed
blocked_by:
  - 01-velomark-solid-v2-audit
  - 03-sqlite-schema-and-seq
---

# Chat State Port & Adaptation Strategy

## Question

How should we port `session-store.ts`, `token-batcher.ts`, `ws-client.ts`, and `message-timeline.tsx` from `/home/eekrain/CODE/sakti-code` into SolidJS v2, and adapt them to active-only renderer RAM, global `workspaceStatus`, optimistic send reconciliation, and `seq` cursor catch-up?

## Resolution

- **Two-step port & adapt**: First port `session-store.ts`, `token-batcher.ts`, `create-virtual-list.ts`, `message-timeline.tsx`, and `markdown.tsx` 1:1 into SolidJS v2 (preserving `msgLocation` O(1) lookup, microtask `TokenBatcher`, and primitive-key `<For each={visibleKeys()}>` virtualization); then adapt to active-only renderer RAM + `beforeSeq` / `seq` catch-up + Effect v4 WS protocol.
- **DDD placement**: Chat stores/timeline/markdown in `apps/desktop/src/domains/chat/`; shared WS client in `apps/desktop/src/shared/lib/ws-client.ts`.
