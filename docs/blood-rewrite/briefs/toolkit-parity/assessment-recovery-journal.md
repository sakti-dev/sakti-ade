# assessment recovery journal

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/toolkits/codemode/assessment_recovery.blood` | Keep and use `assessment_recovery_state_visible`. Add adjacent focused tests. |
| `apps/host-blood/src/toolkits/codemode/assessment_submission.blood` | Reuse AssessmentBinding and the transactional owner contract. |
| apps/host/src/toolkits/codemode/assessment/recovery.rs and apps/host/reylo/schema.sql | Rust reference for persisted behavior and refusals. |

Port candidate classification and atomic successor reservation. Match reason precedence and exact active attempt, recheck owner and empty effects, and require a validated native witness via an injected verifier. Persist one successor and the existing aggregate member receipt in the same transaction. Return the launch record for after commit. Test stale/replay, one-successor fencing and effects refusal. Leave Iroh wiring and native launch to integration.

The starter adapts a small Rust predicate directly. The remaining work is
stateful SQLite and production owner logic. Shared checkout. Edit only the
starter and adjacent tests. Follow the shared guide for Python. Parent
owns compilation, integration, E2E and commit. Report the reused starter,
remaining dependencies, and focused verification command.
