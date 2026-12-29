# Wave 2A — Missions Specify Dead Code Cleanup

Shared guide: [README.md](README.md)

| Artifact | What to use |
| --- | --- |
| Shared guide | `docs/blood-rewrite/briefs/bandage-cleanup/README.md` — deletion safety rules, Blood `0.0.25` traps, verification loop, 5-section handoff. |
| Assigned scope | `apps/host-blood/src/missions/specify/**` |
| Target count | 11 exact `bandage 0.2.2` findings below (baseline `apps/host-blood/src`). |

## Lane-Specific Notes

- `LeaderTurnCapabilities.merge_fenced` and `RefCaptured.expected` are `unused-field`: verify all struct literals repo-wide before removing. If initializers live outside `src/missions/specify/**`, skip the field deletion and list them in Section 4.
- Keep all `pub` DAG validators (`validate_mode_coverage`, `validate_dag`, etc.) and `ContractFreeze` intact — they are used by `src/evals/`.

## Exact Targets

```text
[error unused-function] apps/host-blood/src/missions/specify/leader_approval.blood:801  host_blood.missions.specify.leader_approval_authority_current
[error unused-function] apps/host-blood/src/missions/specify/leader_approval.blood:997  host_blood.missions.specify.leader_approval_switch_mode
[error unused-function] apps/host-blood/src/missions/specify/leader_control.blood:1348  host_blood.missions.specify.leader_rework_outcome
[error unused-function] apps/host-blood/src/missions/specify/live_leader_runtime.blood:11  host_blood.missions.specify.live_leader_tool_names
[error unused-function] apps/host-blood/src/missions/specify/live_leader_runtime.blood:628  host_blood.missions.specify.live_leader_tool_names_for
[error unused-function] apps/host-blood/src/missions/specify/references.blood:555     host_blood.missions.specify.ref_optional_param
[error unused-function] apps/host-blood/src/missions/specify/sqlite.blood:31          host_blood.missions.specify.sql_exec_auto
[error unused-function] apps/host-blood/src/missions/specify/sqlite.blood:1352        host_blood.missions.specify.single_project
[error unused-function] apps/host-blood/src/missions/specify/validation.blood:182     host_blood.missions.specify.validate_deliverables
[warn unused-field] apps/host-blood/src/missions/specify/live_leader_runtime.blood:315  host_blood.missions.specify.LeaderTurnCapabilities.merge_fenced
[warn unused-field] apps/host-blood/src/missions/specify/references.blood:1246    host_blood.missions.specify.RefCaptured.expected
```

## Checks

1. Verify zero references with `rg -n` for each symbol before deleting.
2. Run `cd apps/host-blood && nix develop ../.. -c blood check --all-errors` until `ok: check` (stop and report if only cross-lane errors remain).
3. Return the 5-section handoff from [README.md](README.md#5-worker-handoff-format-required).
