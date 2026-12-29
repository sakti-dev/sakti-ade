# Wave 1D — Workers, Projects, Agents & Small Domains Dead Code Cleanup

Shared guide: [README.md](README.md)

| Artifact | What to use |
| --- | --- |
| Shared guide | `docs/blood-rewrite/briefs/bandage-cleanup/README.md` — deletion safety rules, Blood `0.0.25` traps, verification loop, 5-section handoff. |
| Assigned scope | `apps/host-blood/src/workers/**`, `apps/host-blood/src/projects/**`, `apps/host-blood/src/agents/**`, `apps/host-blood/src/db/**`, `apps/host-blood/src/conversations/**`, `apps/host-blood/src/evals/**` |
| Target count | 12 exact `bandage 0.2.2` findings below (baseline `apps/host-blood/src`). |

## Lane-Specific Notes

- `StageError.{NoChanges, AlreadyStaged}` (`projects/onboarding/ready.blood:164-165`) are `unused-variant`; verify no exhaustive `match` outside your scope breaks if removed.
- Do NOT touch `build_preset_grant` in `src/agents/runtime/presets.blood` or `src/evals/runner.blood` (intentionally kept).
- Do NOT touch `src/agents/catalog.blood`, `src/agents/codemode_bridge.blood`, `src/agents/runtime/runner.blood`, or `src/projects/onboarding/session.blood` if uncommitted integration edits are pending in the base commit.

## Exact Targets

```text
[error unused-function] apps/host-blood/src/projects/onboarding/sqlite.blood:850      host_blood.projects.onboarding.saved_review
[error unused-function] apps/host-blood/src/workers/__test__/coordination_tests.blood:122  host_blood.workers.cc_exec
[error unused-function] apps/host-blood/src/workers/__test__/recovery_notice_store_tests.blood:118  host_blood.workers.wrn_state
[error unused-function] apps/host-blood/src/workers/coordination.blood:660            host_blood.workers.read_worker_todos
[error unused-type] apps/host-blood/src/workers/attempt_details/store.blood:250   host_blood.workers.attempt_details.StoredSelection
[error unused-type] apps/host-blood/src/workers/attempt_details/store.blood:256   host_blood.workers.attempt_details.StoredConfiguration
[error unused-type] apps/host-blood/src/workers/chat.blood:192                    host_blood.workers.WcAssignment
[warn unused-const] apps/host-blood/src/agents/profiles.blood:13                  host_blood.agents.PROFILE_LIMIT
[warn unused-const] apps/host-blood/src/workers/__test__/coordination_tests.blood:10  host_blood.workers.CC_BUILD_B
[warn unused-const] apps/host-blood/src/workers/run.blood:22                      host_blood.workers.WORKER_REPLY_BYTES
[warn unused-variant] apps/host-blood/src/projects/onboarding/ready.blood:164  host_blood.projects.onboarding.StageError.NoChanges
[warn unused-variant] apps/host-blood/src/projects/onboarding/ready.blood:165  host_blood.projects.onboarding.StageError.AlreadyStaged
```

## Checks

1. Verify zero references with `rg -n` for each symbol before deleting.
2. Run `cd apps/host-blood && nix develop ../.. -c blood check --all-errors` until `ok: check` (stop and report if only cross-lane errors remain).
3. Return the 5-section handoff from [README.md](README.md#5-worker-handoff-format-required).
