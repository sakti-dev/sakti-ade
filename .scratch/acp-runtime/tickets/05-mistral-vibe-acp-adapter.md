---
id: 05-mistral-vibe-acp-adapter
status: open
blocked_by:
  - 02-effect-server-sqlite-tracer
spec: ../spec.md
---

# Mistral Vibe (`vibe-acp`) Adapter, Bounded Crash Retry & `session/load` Handoff

## Goal

Implement the `vibe-acp` stdio JSON-RPC adapter with lazy-spawn on demand, teardown on **Archive**, Effect `Schedule` bounded auto-restart (2–3 retries while open), and `session/load` + `session/new` handoff.

## Acceptance Criteria

- Supports `initialize`, `session/new`, `session/load`, `session/prompt`, `session/cancel`, `session/request_permission`, and `session/update`.
- Unexpected subprocess crashes while the app is open trigger bounded `Schedule` auto-restart before falling back to `interrupted`.
- Switching **Harnesses** or expired `session/load` falls back to `session/new` with a compact handoff from SQLite.
- Subprocesses are lazy-spawned on demand and torn down when a **Mission** is **Archived**.
