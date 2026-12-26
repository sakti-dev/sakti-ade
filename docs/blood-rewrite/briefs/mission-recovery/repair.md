# Repair rounds

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/delivery/recovery_contract.blood` | Use RepairRequest. |
| `apps/host-blood/src/missions/delivery/reviews.blood` | Reuse retry phase and current review projection. |
| `apps/host-blood/src/missions/merge/multi_merge.blood` | Preserve existing per-Project receipts and require fresh approval. |
| `apps/host/src/missions/work_slices/adjustment.rs` | Reference append-only declarations and validation. |

Own `missions/delivery/repair.blood`, `reviews.blood` if needed, and
colocated tests. Expose `queue_repair(path: str, graph: Graph, request: RepairRequest, ts_ms: u64) -> bool`
with Fs and Clock and delivery Error. True is fresh, false exact replay.
One transaction checks current review ID and ChangesRequested or a
blocked/stale Merge tied to that review, verifies no Merge is queued or
running or Done, rejects stale approvals and appends explicit operator
slices. Reject existing IDs, unknown Projects, Projects with merge
receipts, invalid dependency graphs and nonempty reference lists for
this wave. Dependencies may target a previously integrated slice or
another new slice. Keep approved spec, original graph, existing slices
and all merge receipts. Persist command replay and switch review to the
existing retry phase while new slices prevent Verify from starting.
New Verify runs over all Projects and old approval cannot start a new
Merge. First test stale review, atomic admission, preserved receipts and
dependent slices. The Rust behavior is private orchestration tied to the
full Host and SQL, so use the existing queue_review code as a starter.
