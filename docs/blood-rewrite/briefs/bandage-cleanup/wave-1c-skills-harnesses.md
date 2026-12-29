# Wave 1C — Skills, Harnesses, Bootstrap & Plan Dead Code Cleanup

Shared guide: [README.md](README.md)

| Artifact | What to use |
| --- | --- |
| Shared guide | `docs/blood-rewrite/briefs/bandage-cleanup/README.md` — deletion safety rules, Blood `0.0.25` traps, verification loop, 5-section handoff. |
| Assigned scope | `apps/host-blood/src/skills/**`, `apps/host-blood/src/harnesses/*.blood`, `apps/host-blood/src/bootstrap/**`, `apps/host-blood/src/plan/**` (do NOT touch `src/harnesses/providers/**`) |
| Target count | 17 exact `bandage 0.2.2` findings below (baseline `apps/host-blood/src`). |

## Lane-Specific Notes

- `HarnessError.UnsafeArchive` (`harnesses/roles.blood:12`) is an `unused-variant`; verify no `match` arm outside your scope requires it before removing.
- In `plan/__test__/turns_tests.blood` and `skills/__test__/install_tests.blood`, remove only unused test helpers/consts.
- Do NOT touch `src/skills/__test__/workflow_tests.blood` (already fixed in working tree).

## Exact Targets

```text
[error unused-function] apps/host-blood/src/bootstrap/admission.blood:3               host_blood.bootstrap.permits_migration
[error unused-function] apps/host-blood/src/harnesses/installation.blood:479          host_blood.harnesses.harness_install_validate_active
[error unused-function] apps/host-blood/src/harnesses/process_scope.blood:44          host_blood.harnesses.harness_systemd_tool
[error unused-function] apps/host-blood/src/harnesses/process_scope.blood:73          host_blood.harnesses.harness_systemd_cgroup_path
[error unused-function] apps/host-blood/src/plan/__test__/turns_tests.blood:94        host_blood.plan.turns_first_scope
[error unused-function] apps/host-blood/src/plan/__test__/turns_tests.blood:687       host_blood.plan.turns_step_unavailable
[error unused-function] apps/host-blood/src/skills/install.blood:483                  host_blood.skills.copy_files
[error unused-function] apps/host-blood/src/skills/install.blood:1054                 host_blood.skills.project_role
[error unused-function] apps/host-blood/src/skills/install.blood:1149                 host_blood.skills.lbl
[error unused-function] apps/host-blood/src/skills/role_glue.blood:82                 host_blood.skills.role_skill_context
[error unused-function] apps/host-blood/src/skills/verify_reader.blood:107            host_blood.skills.verify_skill_read_tool
[error unused-function] apps/host-blood/src/skills/verify_reader.blood:114            host_blood.skills.verify_skill_list_tool
[error unused-function] apps/host-blood/src/skills/workflow.blood:151                 host_blood.skills.workflow_role_label
[error unused-type] apps/host-blood/src/skills/install.blood:87                   host_blood.skills.ProjectSkillRef
[warn unused-const] apps/host-blood/src/plan/__test__/turns_tests.blood:16        host_blood.plan.TURNS_PROJ_B
[warn unused-const] apps/host-blood/src/skills/__test__/install_tests.blood:5     host_blood.skills.I_REQ_OTHER
[warn unused-variant] apps/host-blood/src/harnesses/roles.blood:12             host_blood.harnesses.HarnessError.UnsafeArchive
```

## Checks

1. Verify zero references with `rg -n` for each symbol before deleting.
2. Run `cd apps/host-blood && nix develop ../.. -c blood check --all-errors` until `ok: check` (stop and report if only cross-lane errors remain).
3. Return the 5-section handoff from [README.md](README.md#5-worker-handoff-format-required).
