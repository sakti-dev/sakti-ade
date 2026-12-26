# Lifecycle and Resume All

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/lifecycle/{contract,phase}.blood` | Shared Phase and translated phase mapping. |
| `apps/host-blood/src/missions/work_slices/multi_scheduler.blood` | Existing control, restart and generation rules. |
| `apps/host/src/missions/lifecycle/mod.rs` | Reference projection and replay behavior. |
| `.scratch/blood-rewrite/mission-lifecycle/typed/translation.json` | Translation evidence. |

Own `src/missions/lifecycle/lifecycle.blood`, phase.blood and tests in
that domain under apps/host-blood. Expose
`snapshot(path: str, mission_id: str) -> Snapshot` and
`resume_all(path: str, mission_id: str, request: ResumeRequest, ts_ms: u64) -> bool`,
with Fs/Clock and delivery.Error. Read the current Mission, approved Build,
review and Merge state from one snapshot. Prefer persisted blockers and
earliest actionable phase. Scope replay to Mission/request ID; true fresh,
false replay. Resume host-interrupted claims only, using the same
attempt/base and incremented generation. User-paused/cancelled state
requires its explicit control. Avoid bypassing pin/intent checks.
For resumable Verify interruption reuse retry semantics. Never
auto-authorize Merge. Durable partial progress must survive a read/write
failure and exact replay. Coordinate any scheduler helper needed with
parent. First check host interruption versus user pause, exact replay,
and unchanged Workspace/attempt identity. Expose any additive SQL as a
named constant for the coordinator to put in the common Reylo migration.
