# Complete plain Specification revision parity

Read `AGENTS.md` and the shared briefs guidance. Extend the Specification
inheritance implementation. Parent handles Iroh integration and acceptance.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/specify/references.blood` | Start from `inherited_reference_ids`. Reuse the validated snapshot for the plain-save deliverable check and the existing check capture functions. |
| `apps/host-blood/src/missions/specify/controls.blood` | `save_revision` already copies prior evidence. Match exact Rust errors and plain-save content semantics. |
| `apps/host/src/missions/specify/store.rs` | Match `save_sqlx`, including prior deliverables, validated references and replay. |
| `apps/host/src/missions/specify/{http,references}.rs` | Match snapshot errors and check capture behavior. Verify where Rust requires captured bytes and where it refuses a plain retarget. |
| `apps/host-blood/src/missions/specify/__test__/controls_tests.blood` | Extend the actual save path and replay cases, keeping legacy table compatibility. |

Check that a missing or foreign `reference_id` cannot be saved, the typed
contract error reaches the correct wire status, and invalid saves write no
revision, operation receipt or gate update. Compare plain and referenced
save behavior for a first or changed Mission-worktree check. Add missing
capture only where Rust captures and preserve cases Rust refuses. Ensure a
retry still reuses the recorded revision. Storage and service wiring use the
existing Blood implementation without a suitable typed translator input.
Coordinate the shared build slot with the parent and report exact remaining
differences with their Rust paths.
