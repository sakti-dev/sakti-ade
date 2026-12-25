# Code Mode and Psychoscript

Read the [wave boundaries](README.md#handoff-boundaries). Own
`apps/host-blood/src/toolkits/codemode/` and its module tests. For Onboarding
intent parsing and its tests, see
[`projects/onboarding/ready.blood`](../../../../apps/host-blood/src/projects/onboarding/ready.blood).
Coordinate helper entry-point packaging and dependency pins with the
integration owner.

1. Fetch the pinned tag in a scratch directory with
   `giget gh:anomalyco/psychoscript#v0.21.0 <scratch-dir>`. The upstream
   Blood workspace checked and passed 22 runtime tests on our pinned
   compiler. Start with one script that awaits a named host binding and
   returns a JSON value. Use the pure Blood core with explicit bindings.
2. Run one script per disposable helper process. Test a bounded call/reply
   exchange using a fake dispatcher. Preserve call correlation and
   structured errors. Use the [existing QuickJS IPC](../../../../crates/codemode-helper/src/ipc.rs)
   as a compatibility reference. Configure script limits and enforce a
   Host-side deadline with cancellation and process cleanup. Exercise
   malformed replies, timeout, and cancellation in the focused tests.
3. Expose only the catalog provided for the active turn. For
   `onboarding.ready`, take the shape and validation cues from the
   [Rust handler](../../../../apps/host/src/projects/onboarding/codemode.rs).
   Forward validated intent to the Host and let the coordinator resolve
   the draft and stage the review. Test that a stale turn cannot stage it
   and that `validate_only` leaves the review unchanged. Keep approval
   and Git application on the Iroh coordinator path.
4. Hand off a fake ACP script that can drive this path in the combined
   test. Report which current Code Mode script features the smoke script
   exercised and which compatibility gaps remain.

Use the [tagged Blood embedding API](https://github.com/anomalyco/psychoscript/blob/v0.21.0/blood/ARCHITECTURE.md#native-blood-api--os-service-split).
Keep OS access on the Host side of the binding. Persisted VM snapshots and
cross-restart continuation are a later slice, after tool replay semantics
are defined. Use fake ACP throughout.
