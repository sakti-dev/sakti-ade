# Wave 2B — Missions Work Slices, Build & Delivery Dead Code Cleanup

Shared guide: [README.md](README.md)

| Artifact | What to use |
| --- | --- |
| Shared guide | `docs/blood-rewrite/briefs/bandage-cleanup/README.md` — deletion safety rules, Blood `0.0.25` traps, verification loop, 5-section handoff. |
| Assigned scope | `apps/host-blood/src/missions/work_slices/**`, `apps/host-blood/src/missions/build/**`, `apps/host-blood/src/missions/delivery/**` |
| Target count | 13 exact `bandage 0.2.2` findings below (baseline `apps/host-blood/src`). |

## Lane-Specific Notes

- Removing `check_snapshot_digest_in_db` (`build/preview.blood:930`) likely pairs with removing `PreviewDigestRow`, `PreviewContentRow`, and `CHECK_LIMIT` in the same file.
- Verify `leader_adjustment_pending`, `leader_adjustment_held`, `ladj_decode_requires`, and `LadjHeldRow` together in `work_slices/leader_adjustment.blood`.
- In `work_slices/multi_scheduler.blood`, check `SLICE_SELECT`, `append_activity`, and `approve_registered` carefully for any SQL migration leftover vs missing call site.

## Exact Targets

```text
[error unused-function] apps/host-blood/src/missions/build/preview.blood:930          host_blood.missions.build.check_snapshot_digest_in_db
[error unused-function] apps/host-blood/src/missions/work_slices/leader_adjustment.blood:209  host_blood.missions.delivery.leader_adjustment_pending
[error unused-function] apps/host-blood/src/missions/work_slices/leader_adjustment.blood:220  host_blood.missions.delivery.leader_adjustment_held
[error unused-function] apps/host-blood/src/missions/work_slices/leader_adjustment.blood:290  host_blood.missions.delivery.ladj_decode_requires
[error unused-function] apps/host-blood/src/missions/work_slices/multi_scheduler.blood:2032  host_blood.missions.delivery.append_activity
[error unused-function] apps/host-blood/src/missions/work_slices/multi_scheduler.blood:2110  host_blood.missions.delivery.approve_registered
[error unused-type] apps/host-blood/src/missions/build/preview.blood:190          host_blood.missions.build.PreviewDigestRow
[error unused-type] apps/host-blood/src/missions/build/preview.blood:208          host_blood.missions.build.PreviewContentRow
[error unused-type] apps/host-blood/src/missions/work_slices/leader_adjustment.blood:198  host_blood.missions.delivery.LadjHeldRow
[error unused-const] apps/host-blood/src/missions/build/preview.blood:221          host_blood.missions.build.CHECK_LIMIT
[error unused-const] apps/host-blood/src/missions/work_slices/multi_scheduler.blood:115  host_blood.missions.delivery.SLICE_SELECT
[warn unused-const] apps/host-blood/src/missions/work_slices/__test__/adjustment_tests.blood:11  host_blood.missions.delivery.AD_REQUEST_3
[warn unused-const] apps/host-blood/src/missions/work_slices/__test__/multi_scheduler_tests.blood:22  host_blood.missions.delivery.MS_COMMIT_C
```

## Checks

1. Verify zero references with `rg -n` for each symbol before deleting.
2. Run `cd apps/host-blood && nix develop ../.. -c blood check --all-errors` until `ok: check` (stop and report if only cross-lane errors remain).
3. Return the 5-section handoff from [README.md](README.md#5-worker-handoff-format-required).
