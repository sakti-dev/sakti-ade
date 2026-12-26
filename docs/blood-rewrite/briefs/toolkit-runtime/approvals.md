# Code Mode approval decisions

- Rust reference `apps/host/src/toolkits/codemode/approvals.rs`.
- Own `apps/host-blood/src/toolkits/codemode/approvals.blood`,
  `src/transport/codemode_approval_wire.blood`, and adjacent tests.
- The in-place mode narrowing predicate is in
  `src/toolkits/codemode/approval_rules.blood`. Typed artifacts are
  under `.scratch/blood-rewrite/toolkit-runtime/typed/`.

Port persisted approval decisions and a service that a live turn
can call to stage and resolve a ticket. Bind the ticket to the
Host-issued scope, active lease and exact normalized action. Use
the shared Rust receipt tables where compatible. First test drives
POST `/v1/codemode/approvals/{approval_id}` with strict allow/deny
input, then tests stale lease, duplicate decision and turn closure.
A decision must never execute the action directly. Parent wires the
service into role and Bash bindings after both compile.
