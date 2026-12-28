# Assessment result submission

The Rust assessment runner exposes just the owner's result-submission
tool. Use `apps/host/src/toolkits/codemode/assessment.rs` for discovery and
refusal rules, and `assessment/journal.rs` for ownership and settlement.
Worker recovery and Merge repair supply different submission names and
validators. A valid result only makes a proposal available to the owning
service. Application remains with that service.

Prepare the Assessment grant and durable write boundary separately from
provider startup. Abort on revoked parent ownership or cancellation.
Reject unknown names, approval-only operations, invalid payloads and
duplicate submissions. Verify discovery, refusal and exact settlement
under fake ACP, then reopen a disposable database to verify that the owner
observes one result. Port workspace recovery only after the owner can
reconcile and wake a durable attempt.

The [submission writer](../../../../apps/host-blood/src/toolkits/codemode/assessment_submission.blood)
uses the existing attempt tables. It stores one raw result under the
current attempt after the owner rechecks its durable assignment in the
same transaction. The publication and the owner's subsequent application
are separate steps.

Worker advice validation belongs in
`apps/host-blood/src/toolkits/codemode/assessment_worker_advice.blood`.
Keep its action predicate and typed reply. Port the exact object boundary,
required nullable direction, and prose checks in
`apps/host/src/workers/recovery/wire.rs`. Verify malformed and valid
examples without depending on provider startup.
