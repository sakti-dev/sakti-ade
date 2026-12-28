# Build Leader write admission

Extend the in-place `leader_approval_workspace_mutation` predicate in
`apps/host-blood/src/missions/specify/leader_write_admission.blood`.
Build the admission helper for the three live workspace mutations.
Use `leader_approval_grant`, `leader_approval_lease`,
`leader_approval_action` and `leader_approval_verify_grant` in
`leader_approval.blood`. Read the existing Leader approval brief and
Rust `apps/host/src/missions/specify/bindings.rs` for authority and mode
switch behavior. The caller supplies real durable script ID, ordinal,
remaining deadline, scope and normalized arguments. Return the freshly
checked exact mount only after approval, or a typed refusal.
Use the shared `ApprovalAdmission` seam. Cover denied, stale, allowed,
and interrupted decisions with fakes.

Own only the new module and its test. Parent wires the dispatcher, Iroh
route, approval events and write execution. Reuse existing bindings and
ledger types. This starter is direct adaptation of runtime wiring.
