# Bash stdout read failure

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/toolkits/workspace/bash.blood` | Start at `bash_capture_failed_status` and the stdout loop in `lab_launch`. Introduce a narrow test seam around the output read with the production path still using the same child read and timeout. |
| `apps/host-blood/src/toolkits/workspace/__test__/bash_capture_failure_tests.blood` | Extend the existing temporary Worktree and output store fixture with direct read fault coverage after receiving a prefix. |
| `apps/host/src/toolkits/workspace/bash.rs` | Compare the stdout reader error branch and reconcile its process status, exit code, saved prefix, and filter response with Blood before selecting assertions. |

Commit `33e7fce1` verified the writer lease and saved output replay. The
existing focused test injects an append error through SQLite. This slice
only covers an error reported by the stdout reader itself.

Inject the error after at least one successfully captured chunk. Verify the
saved prefix, incomplete marker, status and exit-code behavior. Reuse the
existing capture and settlement path. Keep real timeouts, cancellation
and sandbox admission on their current paths. Review the filter behavior
under the same error if the seam can cover it.

Own only the two Blood files above. The stdout fault seam depends on
Blood's child I/O API and existing sandbox launcher. Use the existing Blood
loop as the starter. Parent runs compilation and headless Iroh E2E.
Follow the shared guide and report exact checks and any observed
differences in the Rust error branch.
