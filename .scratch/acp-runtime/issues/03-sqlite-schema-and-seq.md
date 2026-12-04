---
id: 03-sqlite-schema-and-seq
label: wayfinder:grilling
status: closed
blocked_by: []
---

# SQLite Schema, Normalized Blocks & `seq` Cursor

## Question

What is the exact SQLite schema in Electron `userData` for Projects, Missions (including `harnessId`, `harnessSessionId`), turns/normalized ACP-aligned blocks (`rawPayload` optional), monotonic `seq` cursor per Workspace, `interrupted` turn tracking, and persisted pending permission requests?

## Resolution

- **Tables**: `projects`, `workspaces` (`plan | mission`, `harness_id`, `harness_session_id`, `next_seq`), `turns` (`seq`, `harness_id`, `status`, `user_text`, `usage_json`), `blocks` (`turn_id`, `workspace_id`, `seq`, `kind`, `content_json`, `raw_payload_json`, `status`), and `pending_permissions`.
- **Write batching**: Buffered ~250ms flushes for streaming deltas, plus immediate flush on `tool_call`, `permission`, `turn_end`, or shutdown.
- **Driver**: `better-sqlite3` with WAL mode (`PRAGMA journal_mode = WAL`).
