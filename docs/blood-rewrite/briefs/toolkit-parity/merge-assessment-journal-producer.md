# merge assessment journal producer

Starter in `apps/host-blood/src/missions/merge/assessment_journal.blood`. This draft adapts a small Rust predicate or
descriptor operation by hand. Translation would not cover the SQLite,
descriptor, or regex runtime work needed here.

Add the producer-side transaction for Merge Assessment authority. Port Rust `store.rs` authorize/claim/park and `ASSESSMENT_INPUT` where relevant to a repair operation: exact reviewed Build/member/version, frozen conflict evidence, active/parked transitions and replay fencing. Use the existing `host_blood.missions.merge_assessment_authority` and `merge_assessment_input` contract and Reylo schema. Own this new journal module and adjacent tests. Leave runtime invocation, shared owner code, Iroh and candidate application to integration. Verify a disposable SQLite fixture using the existing Blood test style: stale input, valid live and parked rows accepted by the owner, and no duplicate effects.

Shared checkout. Parent owns compilation, headless E2E and commit. Follow
the shared guide for Python. Report the exact focused verification command.
