# Live Code Mode approval admission

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/toolkits/codemode/approval_admission_contract.blood` | Bind `ApprovalAdmission.wait(ApprovalWait)` and report the services the parent needs to provide. |
| `apps/host-blood/src/toolkits/codemode/approvals.blood` | Existing `Approvals`, `ApprovalLease`, `ApprovalAction` and `ApprovalTicket`. Own this file, a new adjacent admission module and their local tests. |
| `apps/host-blood/src/transport/restricted_runtime.blood` | Parent wiring seam. Existing Restricted Worker workspace consent is already generation-fenced. |
| `apps/host/src/toolkits/codemode/approvals.rs` | Reference `ApprovalBroker`, `Lease`, `Pending`, session action grants and mode switch semantics. |

Add a live admission service that takes an authorized lease, exact action
and a deadline. Persist the pending card, wait for its Iroh decision, and
check cancellation and the current generation before returning admission.
The parent executes the action only after admission. Preserve session grant
scope and compare action identity, including Project and target. Only report
a switched mode when the existing Host authority persisted it. Coordinate
with the parent if this needs access to mission transition code.

Start with a staged action and fake wait lifecycle. Check denial, replay,
generation change, cancellation, and that a grant for one Project is never
reused for another. Document the ledger identity the dispatcher must supply
and any migration requirements. Keep role and Iroh wiring with the parent.
