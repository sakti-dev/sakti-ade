# Assessment attempt settlement and advisory publication

The reservation, submission and payload checks already have focused tests.
The gap is the atomic terminal transition after the provider settles.
Use `apps/host-blood/src/toolkits/codemode/assessment_settlement.blood` and
its terminal-state predicate as the starter. Compare
`apps/host/src/toolkits/codemode/assessment/journal.rs` near the settlement
transaction and `no_effects_sqlx`.

Own settlement and adjacent tests. Reuse `AssessmentBinding`, the
existing authority check and the shared SQLite schema. Compare the
provider's verified outcome with the exact stored submission. Recheck
current ownership, active attempt, cancellation and the no-effects
predicate before deciding a terminal state. Native witness capture is a
separate dependency. A generic error cannot establish pre-offer safety.
A valid successor advisory and its owner publication must commit with
settlement. Preserve the original result path and keep Git application
with the owning service. The parent runs compile, integration and fake ACP
acceptance. No commit.
