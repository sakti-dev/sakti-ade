# assessment merge owner

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/merge_assessment_owner.blood` | Keep and use `merge_assessment_version_current`. Add adjacent focused tests. |
| `apps/host-blood/src/toolkits/codemode/assessment_submission.blood` | Reuse AssessmentBinding and the transactional owner contract. |
| apps/host/src/missions/merge/store.rs (assessment_input_sqlx and assessment_pins), plus apps/host/src/services.rs | Rust reference for persisted behavior and refusals. |

Port Merge assembly and durable authority/version/receipt guards. Inspect inherited Rust rows and rebuild from frozen conflict evidence. Verify exact selected configuration and approved inputs, reject a finished member, expose the separate read-only pin-check seam for checkout and Git evidence. Do not create commits, update refs or accept Merge. Test live versus parked versions and changed receipts or pins.

The starter adapts a small Rust predicate directly. The remaining work is
stateful SQLite and production owner logic. Shared checkout. Edit only the
starter and adjacent tests. Follow the shared guide for Python. Parent
owns compilation, integration, E2E and commit. Report the reused starter,
remaining dependencies, and focused verification command.
