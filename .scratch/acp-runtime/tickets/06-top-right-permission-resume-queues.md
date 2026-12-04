---
id: 06-top-right-permission-resume-queues
status: open
blocked_by:
  - 04-wire-chat-ws-active-ram
  - 05-mistral-vibe-acp-adapter
spec: ../spec.md
---

# Top-Right Permission Queue & Force-Close Resume-All Toast

## Goal

Implement the non-blocking **top-right** floating **Permission Queue** across all background **Missions** and the **Resume All** recovery toast for `interrupted` turns on app reopen.

## Acceptance Criteria

- Background **Mission** `session/request_permission` events appear in a non-blocking top-right queue with **Approve**, **Deny**, and **Open Mission** actions without stealing focus.
- Reopening the app with `interrupted` turns in SQLite surfaces a non-blocking top-right toast (`"N missions were interrupted — [Resume All] [Dismiss]"`).
- Clicking **Resume All** resumes all interrupted **Missions** in parallel.
