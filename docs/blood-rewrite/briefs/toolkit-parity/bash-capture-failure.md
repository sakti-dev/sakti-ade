# Bash capture-failure parity

Use `bash_capture_failed_status` in `apps/host-blood/src/toolkits/workspace/bash.blood`
as the starter. In `apps/host/src/toolkits/workspace/bash.rs`, compare
`capture_failed`, `mark_incomplete` and the filter reply. Preserve captured
prefix bytes and the distinction between a nonzero shell exit, timeout,
cancellation and broken capture. Give the caller the Rust-compatible
interrupted/capture result and verify that saved output remains readable.

Own `workspace/bash.blood`, adjacent focused tests, and call-site changes
only if necessary. Do not edit `codemode/bash_output.blood` or its tests.
Report any output-store contract change needed to integration. Run-long
writer locking stays separate. The starter is handwritten since this is
process and persistence wiring. Parent owns compilation, headless E2E and
commit. Follow the shared guide for Python.
