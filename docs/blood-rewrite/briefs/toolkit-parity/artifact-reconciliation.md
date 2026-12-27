# Artifact reconciliation after interruption

Own a new small Code Mode reconciliation module and its focused tests.
Start from `artifact_publish.blood`, which publishes the artifact under a
durable receipt, and `durable_runtime.blood`, which settles the enclosing
run. Compare Rust's cleanup and startup boundaries. Identify and cover
the crash window between file publication and receipt commit. Preserve the
private artifact namespace and existing receipts. Provide a callable
startup reconciliation function only if the boundary can safely exclude
live writers and scope deletion to Host-owned artifacts. Parent owns
live startup wiring and tests. Follow AGENTS.md. No commit.

The implementation reconciles the overflow directory under a SQLite
writer transaction, before the Host announces its Iroh endpoint.
Five focused tests passed, covering rollback after publication, contention
with a live publisher, retained receipts, malformed paths and a missing
artifact directory. The public artifact fixture checks startup removal
of unreceipted leaves while preserving a committed receipt and unrelated
files. This work is specific to the overflow publication crash window.
