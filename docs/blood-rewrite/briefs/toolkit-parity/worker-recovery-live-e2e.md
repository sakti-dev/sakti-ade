# Worker recovery live acceptance fixture

Prepare a disposable Python Iroh fixture for live Worker recovery using the
existing `legacy_integration_retry.py` environment and the Rust-format Worker
authority in `src/transport/__test__/worker_recovery_assessment_tests.blood`.
The parent owns scheduler wiring and runs E2E. Do not build or edit Blood or
Rust sources. Record exact fixture entry points and assumptions.

Seed a failed Rust-format Worker whose authorized recovery evidence is
complete. Start the Blood Host over Iroh with fake ACP and Psychoscript.
Require the reserved provider to see the frozen prompt and private cwd, call
`assessment.submit_worker_recovery_advice`, and finish. Poll the public
recovery route for its ready advice. Restart and confirm replay returns the
original advice and does not launch a second provider. Keep temporary state
disposable and confine changes to the new fixture. This is a Python harness
derived from the existing tests, so Rust-to-Blood translation does not apply.
