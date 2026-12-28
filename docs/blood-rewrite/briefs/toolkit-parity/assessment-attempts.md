# Assessment attempt reservation and admission

The result dispatcher and Worker/Merge payload checks already passed five
focused tests. Build the durable attempt lifecycle used before the result
dispatcher starts. Use the in-place `AssessmentReservation` starter in
`apps/host-blood/src/toolkits/codemode/assessment_attempts.blood` and the
reference `apps/host/src/toolkits/codemode/assessment/journal.rs`.

Own only that new module and adjacent tests. Reuse `AssessmentBinding`
and the real schema. Reserve a session plus its original attempt in one
transaction. Recheck current parent authority before moving a reservation
to running; retain any already-claimed attempt on retry. Verify concurrent
or repeated admission and stale owner refusal. Keep production owner
registration and provider launch for parent integration. Parent runs all
compilation and headless acceptance. No commit.
