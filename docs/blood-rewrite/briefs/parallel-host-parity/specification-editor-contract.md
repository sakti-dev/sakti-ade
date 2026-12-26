# Specification editor wire contract and Leader snapshots

Read `AGENTS.md` and shared briefs guidance. Continue the Specification lane
through the Rust-compatible editor request and Leader worktree check capture.
Parent is verifying the earlier legacy-form save from a frozen copy.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/specify/plain_save.blood` | Start with `PlainSaveRequest` and `plain_content_for_prior`. Keep omitted and explicitly present Deliverables distinct. |
| `apps/host/src/missions/specify/{http,store,references}.rs` | Match `save`, `save_sqlx`, `capture_proposal` and `capture_check`. |
| `apps/host-blood/src/missions/specify/{controls,references,sqlite}.blood` | Reuse validated prior evidence, typed errors, atomic SQLite saves, and existing capture helpers. |
| `apps/host-blood/src/transport/lifecycle_runtime.blood` | Route canonical `content`, keeping the existing `proposal` request and its replay behavior. |

Canonical example `{"method":"PUT","path":"/v1/missions/<id>/specification","body":{"request_id":"<uuid>","expected_revision":1,"content":{"markdown":"Revised","projects":[]}}}`.
Keep Project appendix text and return the Rust revision shape with 201 on
creation and 200 on replay. Validate inherited Deliverables against saved
evidence and preserve existing receipts and explicit empty semantics. For
Leader promotion, capture an explicit `mission_worktree` check from the
Host-approved checkout and reuse its saved bytes. Keep plain retarget
refusals. Verify both request forms and rollback on capture failure.
No translator applies to database and tool wiring. Coordinate shared tests
with the parent.
