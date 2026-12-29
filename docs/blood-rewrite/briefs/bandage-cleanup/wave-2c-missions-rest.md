# Wave 2C — Missions Approval, Integration, Merge, Verify & Lifecycle Cleanup

Shared guide: [README.md](README.md)

| Artifact | What to use |
| --- | --- |
| Shared guide | `docs/blood-rewrite/briefs/bandage-cleanup/README.md` — deletion safety rules, Blood `0.0.25` traps, verification loop, 5-section handoff. |
| Assigned scope | `apps/host-blood/src/missions/approval/**`, `apps/host-blood/src/missions/integration/**`, `apps/host-blood/src/missions/merge/**`, `apps/host-blood/src/missions/verify/**`, `apps/host-blood/src/missions/lifecycle/**`, `apps/host-blood/src/missions/merge_assessment_owner.blood`, `apps/host-blood/src/missions/workspace_views.blood` |
| Target count | 6 exact `bandage 0.2.2` findings below (baseline `apps/host-blood/src`). |

## Lane-Specific Notes

- `VerifyCodeModeRuntime` (`missions/verify/codedb_access.blood:169`) is flagged `unused-service`: confirm it is not intentionally exported or planned for a pending Verify Code Mode wire-up before deleting (flag in Section 5 if unsure).
- `LcMission.mission_revision` (`missions/lifecycle/lifecycle.blood:42`) is an `unused-field`: verify all struct literals repo-wide before removing.
- Verify `PINNED_EXPLORE_REPORT_SQL` and `MISSION_PERMISSION_OVERRIDE_SQL` are not used by any migration or test.

## Exact Targets

```text
[error unused-function] apps/host-blood/src/missions/approval/explore_reports.blood:52  host_blood.missions.approval.completed_attempt_in_db
[error unused-const] apps/host-blood/src/missions/approval/explore_reports.blood:12  host_blood.missions.approval.PINNED_EXPLORE_REPORT_SQL
[error unused-const] apps/host-blood/src/missions/approval/permission_preference.blood:10  host_blood.missions.approval.MISSION_PERMISSION_OVERRIDE_SQL
[error unused-function] apps/host-blood/src/missions/lifecycle/phase.blood:4          host_blood.missions.lifecycle.phase_from_label
[warn unused-service] apps/host-blood/src/missions/verify/codedb_access.blood:169  host_blood.missions.verify.VerifyCodeModeRuntime
[warn unused-field] apps/host-blood/src/missions/lifecycle/lifecycle.blood:42     host_blood.missions.lifecycle.LcMission.mission_revision
```

## Checks

1. Verify zero references with `rg -n` for each symbol before deleting.
2. Run `cd apps/host-blood && nix develop ../.. -c blood check --all-errors` until `ok: check` (stop and report if only cross-lane errors remain).
3. Return the 5-section handoff from [README.md](README.md#5-worker-handoff-format-required).
