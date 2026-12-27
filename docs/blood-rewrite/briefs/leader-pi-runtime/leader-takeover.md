# Leader takeover Worktree access

Own `apps/host-blood/src/missions/specify/takeover_access.blood` and adjacent tests. You may add a function in `apps/host-blood/src/workers/checkpoint.blood` to reuse guarded worktree validation. Parent owns runner integration, shared compilation and E2E.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/specify/takeover_access.blood` | Keep the strict `takeover_slice_selector` and the active-fenced SQL. Build an Access layer with the caller's existing effect set where practical. |
| `apps/host-blood/src/workers/checkpoint.blood` and `apps/host/src/missions/specify/bindings.rs` | Reuse the same registered checkout, worktree metadata and Git identity checks as the checkpoint. Compare Rust dynamic `slice:<id>` mounts and permission modes. |

Pin the directory identity at takeover admission or refuse a replaced worktree. Stale turn, completed/cancelled takeover, old generation and unrelated active Build cannot access this mount. Preserve the effective permission mode and do not expose a write bypass for Ask for Approval. Explain what is needed for its approval callback if it does not already exist. This lane is SQLite and Git orchestration. Report what you reused and what remains unverified.
