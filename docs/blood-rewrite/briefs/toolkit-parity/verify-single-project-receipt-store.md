# Single-Project Verify receipt storage

Use the optional `ResultView.verdict_receipt` starter in
`apps/host-blood/src/missions/integration/results.blood`. The Single-Project
audit found that `finish_review` persists the projected `Verdict` and loses
the original summary and finding Project/evidence. Multi-Project receipt
storage and the core evidence dispatcher already landed.

Add `finish_review_with_receipt` with the existing `finish_review` arguments
plus `receipt: Option<host_blood.missions.verify.ReviewVerdictReceipt>`.
The existing function delegates with `.None`. Persist the receipt in the
same conditional write as the phase and verdict. Extend the Single-Project
schema using its existing migration mechanism, select and decode the
receipt in results/snapshot reads, and clear it in all existing paths
that reset or invalidate a review. Existing databases and tool-free reviews
must still reopen. Keep `Verdict` as the phase and repair projection.

Own Single-Project persistence and adjacent focused tests for round trip,
stale settlement, migration or reopen, and reset. Expose the stored
receipt through the existing result projection if that follows directly
from storage. Leave the reviewer/runtime binding and fixture to the parent.
Rust reference is `apps/host/src/missions/verify/store.rs`.
The starter is a Blood SQLite adaptation. The parent runs verification.
