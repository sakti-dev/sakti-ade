# Conversation Activity and Reconnect

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/conversations/feed.blood` | Reuse Subscription, Activity and PollResult, plus the generated activity_after_cursor starter. |
| `.scratch/blood-rewrite/host-capabilities/typed/port.blood` | activity_after_cursor is the pure strict ordering rule. |
| `apps/host-blood/src/transport/iroh.blood` | Existing poll ABI; parent owns edits here. Provide hooks/signatures and requested integration changes. |
| `apps/host-blood/iroh/src/main.rs` | Reference for subscriber transport. Parent owns main.rs. |

Own conversations and its focused tests, plus a new iroh/src/subscription.rs
if native work is needed. Start by covering one scope with disconnect, resume
from last applied seq, distinct subscriber cursors, ahead-of-head resync, and
a bounded write deadline that frees slow subscribers without disturbing healthy
ones. Preserve the existing JSON/LF and poll ABI. Keep SQLite journal as source
of truth. Use the Iroh stream's flow control and per-stream state; avoid polling
or queuing unbounded frames while a write is blocked. Handle shutdown and
cancellation explicitly. Provide seam for the parent to wire the new module.
Parent runs two-client fake-ACP E2E across active turn and restart.
