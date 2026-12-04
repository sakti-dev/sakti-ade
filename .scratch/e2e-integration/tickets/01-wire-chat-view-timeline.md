---
id: 01-wire-chat-view-timeline
status: open
spec: ../spec.md
---

# Wire MessageTimeline & Drafts into ChatView

## Goal

Replace the placeholder message list in `apps/desktop/src/domains/chat/components/chat-view.tsx` with `MessageTimeline` backed by `activeSessionStore.store.turns`, and bind the composer input to `getDraft` / `setDraft`.

## Acceptance Criteria

- `ChatView` renders `<MessageTimeline sessionId={...} turns={() => activeSessionStore.store.turns} />`.
- Typing in the composer persists unsent drafts per `workspaceId` via `setDraft` and restores them on workspace switch via `getDraft`.
- Existing `chat-view.test.tsx` and `app.test.tsx` pass.
