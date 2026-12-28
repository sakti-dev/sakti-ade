# Bash output writer lease

Start with `bash_lock_spool_writer` in
`apps/host-blood/src/toolkits/codemode/bash_output.blood`. Compare Rust's
`Writer` in `apps/host/src/toolkits/codemode/store/bash_output.rs`. Keep the
descriptor and exclusive lease from reservation through capture and
settlement. Preserve the committed prefix, `0400` sealing and persisted
capture-failure truncation. Allow startup and eviction to skip a leased
spool without waiting on the lock while holding SQLite's writer lock.

Own the Bash output store/contract, saved launch wiring and their focused
tests. Test that a live lease excludes recovery between chunks, that closing
it allows recovery, and that retry after settlement failure still works.
Keep other Bash authorization and sandbox policies as they are. The starter
uses the existing descriptor API directly. Parent compiles and runs E2E.
Follow the shared worker guide for Python.
