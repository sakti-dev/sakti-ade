# Worker recovery notice producer

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/workers/recovery_notice.blood` | In-place eligibility predicate and startup SQL. Use these in the scan and startup implementations. |
| `apps/host/src/workers/recovery/store.rs` | Port the storage behavior of `scan_sqlx`, `claim_sqlx`, and `restart_sqlx`. Trace `current_sqlx` and the candidate evidence check for eligibility and revalidation. |
| `apps/host-blood/src/workers/assessment_owner.blood` | Reuse the saved Worker, Build, Project and selection bindings. The existing owner reads a live `dispatching` notice and a parked `unavailable` notice. |
| `apps/host-blood/src/transport/assessment_reservation.blood` | The integration caller will pass the claimed notice ID into `produce_assessment_reservation`. The reservation suite already checks stale and duplicate parent authority. |
| `apps/host-blood/src/missions/work_slices/multi_scheduler.blood` | Use the existing scheduler transaction conventions and shared database opener. Keep scheduler calls with the integration owner. |

Implement the notice store under `src/workers/` in a separate module and
place focused tests under its adjacent `__test__/`. Scan only authorized
failed attempts that have the owner evidence Rust requires. Make scanning
idempotent. Claim at most one queued notice per call, revalidate inside the
transaction, and park interrupted dispatches during startup. Return the
exact ID the reservation producer expects.

Verify duplicate scans, competing claims, stale generation or phase,
missing evidence, and startup recovery of a claim. Use the existing SQL
queries and Blood owner store as references. SQL and transaction effects
need direct implementation in Blood. Provider launch, Iroh and full
end-to-end verification stay with integration. Follow the shared worker
guide.
