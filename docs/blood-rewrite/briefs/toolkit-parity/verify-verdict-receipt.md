# Verify verdict receipt

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/verify/verdict_receipt.blood` | Extend the in-place typed receipt and size check into strict parsing, scoped validation, and once-only capture. |
| `apps/host/src/missions/verify/review.rs` | Mirror `parse`, `valid`, and `safe`. |
| `apps/host/src/missions/verify/codemode.rs` | Mirror the precondition and success replies for `verify.submit_verdict`. |
| `apps/host-blood/src/toolkits/codemode/assessment_worker_advice.blood` | Reuse the strict JSON boundary approach where appropriate. |

Own the new receipt module and its adjacent focused tests. Test passing
and findings receipts, malformed objects, foreign Project IDs, duplicate
receipts and evidence prerequisite. The turn-local state should be
instantiated by the integration caller, which supplies confirmed evidence
and checks current review ownership. Keep dispatcher, persistence and
Iroh changes for integration.

Typed JSON and turn-local state are adapted directly from the Rust
contract. Parent runs the combined verification. Follow the shared guide.
