# bash spool settlement

Starter in `apps/host-blood/src/toolkits/codemode/bash_output.blood`. This draft adapts a small Rust predicate or
descriptor operation by hand. Translation would not cover the SQLite,
descriptor, or regex runtime work needed here.

Wire the draft into normal settlement and interrupted-writing recovery with the Rust ordering in `apps/host/src/toolkits/codemode/store/bash_output.rs`. Check retry after publication failure, old writable settled receipts, descriptor identity, and no unsafe pathname mutation. Own Bash output store and adjacent tests. Handle settled mode and related interrupted recovery. Leave run-long writer ownership and capture status for separate work.

Shared checkout. Parent owns compilation, headless E2E and commit. Follow
the shared guide for Python. Report the exact focused verification command.
