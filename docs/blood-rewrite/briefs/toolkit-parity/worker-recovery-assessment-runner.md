# Worker recovery Assessment runner

Use the in-place `reserve_worker_recovery` starter in
`apps/host-blood/src/transport/worker_recovery_assessment.blood`.
Adapt Rust `workers/recovery/leader.rs::request`. Reserve the original
Assessment from the claimed notice and run it through
`run_reserved_assessment_attempt`. Preserve its frozen instructions,
prompt, selection authority and private cwd. Reuse the bounded
Worker advice parser on the receipt's `result_json`.

Implement a `WorkerRecoveryAdviser` layer whose cancellation comes from
the Host and reaches the provider. Prefer existing cancellation and
Assessment dependencies. Original Assessment settlement returns the
result for notice publication, so the adviser must never publish it
itself. The dispatch cycle owns that publication. No provider retry.
Own just this bridge and adjacent focused tests if needed. The parent
owns the Host scheduler, route and every E2E. The starter is a Blood
service composition.
