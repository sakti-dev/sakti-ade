# Work Slice adjustment

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/lifecycle/contract.blood` | AdjustmentRequest and receipt. |
| `apps/host-blood/src/missions/work_slices/adjustment_rules.blood` | Translated external dependency guard. |
| `apps/host-blood/src/missions/work_slices/multi_scheduler.blood` | Durable claims and integration fences. |
| `apps/host/src/missions/work_slices/adjustment.rs::validate_extra_graph` | Replacement frontier and graph rules. |

Own `src/missions/work_slices/adjustment.blood`, adjustment_rules.blood,
and focused tests beneath apps/host-blood. Expose
`adjust_slices(path: str, mission_id: str, request: AdjustmentRequest, ts_ms: u64) -> AdjustmentAccepted`
in `host_blood.missions.delivery`, with Fs/Clock and delivery.Error.
Implement one transactional command for adding slices and retiring
existing quiescent queued/failed/interrupted slices. Refuse running and
awaiting-integration retirement until their work is settled. Never retire
an integrated slice or discard a receipt. Validate effective DAG IDs,
Project membership, external dependencies and stale Build. A dependent
retained slice cannot depend on a retired predecessor. Replacements must
preserve the external prerequisite frontier, including transitive
ancestors. Keep retired attempts readable and fence late outcomes.
Do not edit the shared scheduler without coordinating the specific
projection/claim/Verify predicates with parent. Prefer additive tables
over replacing an existing state CHECK. Provide a named schema constant
for the shared Reylo migration. First tests cover pending dependency
retirement, cycle rejection and same request replay.
