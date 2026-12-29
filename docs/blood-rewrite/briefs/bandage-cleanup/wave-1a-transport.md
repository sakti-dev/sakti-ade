# Wave 1A — Transport Dead Code Cleanup

Shared guide: [README.md](README.md)

| Artifact | What to use |
| --- | --- |
| Shared guide | `docs/blood-rewrite/briefs/bandage-cleanup/README.md` — deletion safety rules, Blood `0.0.25` traps, verification loop, 5-section handoff. |
| Assigned scope | `apps/host-blood/src/transport/**` |
| Target count | 44 exact `bandage 0.2.2` findings below (baseline `apps/host-blood/src`). |

## Lane-Specific Notes

- Several `*_wire` / `*_route` / `*_dispatch` functions (`chat_stream_wire`, `conversation_context_route`, `workspace_recovery_route`, etc.) may be leftovers from the Hono-style `routes.blood` migration. Confirm each endpoint IS registered in the domain's `routes.blood` (or `iroh_dispatch`) before deleting. If an endpoint appears missing from live routing, **do NOT delete it** — report it in Section 5.
- Test-file unused types/consts (`CawErrorReply`, `MiErrorBody`, `AR_M_CANDIDATE`, etc.) can be deleted cleanly once verified unused inside the test file.
- Do NOT touch `src/agents/`, `src/missions/`, or `src/workers/`.

## Exact Targets

```text
[error unused-function] apps/host-blood/src/transport/__test__/agent_config_wire_tests.blood:47  host_blood.agent_wire_selection
[error unused-function] apps/host-blood/src/transport/__test__/mission_permission_wire_tests.blood:79  host_blood.mpw_exec_params
[error unused-function] apps/host-blood/src/transport/chat_stream_wire.blood:224      host_blood.chat_stream_wire
[error unused-function] apps/host-blood/src/transport/codemode/codemode_artifacts_wire.blood:26  host_blood.codemode_artifacts_dispatch
[error unused-function] apps/host-blood/src/transport/codemode/conversation_context_wire.blood:452  host_blood.ctx_query_parts
[error unused-function] apps/host-blood/src/transport/codemode/conversation_context_wire.blood:1082  host_blood.conversation_context_route_ctx
[error unused-function] apps/host-blood/src/transport/codemode/conversation_context_wire.blood:1089  host_blood.conversation_context_route
[error unused-function] apps/host-blood/src/transport/codemode/conversation_context_wire.blood:1122  host_blood.conversation_context_wire
[error unused-function] apps/host-blood/src/transport/http_iroh_bridge.blood:152      host_blood.iroh_envelope_raw_body
[error unused-function] apps/host-blood/src/transport/missions/leader_retry_wire.blood:115  host_blood.leader_retry_wire
[error unused-function] apps/host-blood/src/transport/missions/mission_approval_wire.blood:106  host_blood.mission_approval_wire
[error unused-function] apps/host-blood/src/transport/missions/mission_inventory_wire.blood:76  host_blood.inv_query_text
[error unused-function] apps/host-blood/src/transport/missions/verify_chat_wire.blood:199  host_blood.verify_follow_wire
[error unused-function] apps/host-blood/src/transport/projects/onboarding_wire.blood:707  host_blood.onboarding_mission_git
[error unused-function] apps/host-blood/src/transport/projects/workspace_runtime.blood:72  host_blood.workspace_dispatch
[error unused-function] apps/host-blood/src/transport/projects/workspace_runtime.blood:175  host_blood.workspace_route
[error unused-function] apps/host-blood/src/transport/recovery/workspace_recovery_captain.blood:4  host_blood.captain_workspace_recovery_candidates
[error unused-function] apps/host-blood/src/transport/recovery/workspace_recovery_captain.blood:347  host_blood.cp_db_error
[error unused-function] apps/host-blood/src/transport/recovery/workspace_recovery_onboarding.blood:233  host_blood.ob_exec_tx
[error unused-function] apps/host-blood/src/transport/recovery/workspace_recovery_onboarding.blood:254  host_blood.ob_opt_text
[error unused-function] apps/host-blood/src/transport/recovery/workspace_recovery_onboarding.blood:278  host_blood.ob_db_error
[error unused-function] apps/host-blood/src/transport/recovery/workspace_recovery_roles.blood:69  host_blood.launch_assessment_pi_successor
[error unused-function] apps/host-blood/src/transport/recovery/workspace_recovery_roles.blood:183  host_blood.live_workspace_recovery_route
[error unused-function] apps/host-blood/src/transport/recovery/workspace_recovery_subagent.blood:5  host_blood.subagent_workspace_recovery_candidates
[error unused-function] apps/host-blood/src/transport/recovery/workspace_recovery_subagent.blood:228  host_blood.sgr_db_error
[error unused-function] apps/host-blood/src/transport/recovery/workspace_recovery_wire.blood:427  host_blood.workspace_recovery_receipt_in
[error unused-function] apps/host-blood/src/transport/recovery/workspace_recovery_wire.blood:649  host_blood.workspace_recovery_route
[error unused-function] apps/host-blood/src/transport/recovery/workspace_recovery_worker.blood:159  host_blood.wrc_exec_tx
[error unused-function] apps/host-blood/src/transport/recovery/workspace_recovery_worker.blood:198  host_blood.wrc_opt_text
[error unused-function] apps/host-blood/src/transport/recovery/workspace_recovery_worker.blood:776  host_blood.wrc_json_bool
[error unused-function] apps/host-blood/src/transport/recovery/workspace_recovery_worker.blood:1328  host_blood.wrc_saved_in
[error unused-function] apps/host-blood/src/transport/skills/skills_wire.blood:304    host_blood.skill_local_wire
[error unused-function] apps/host-blood/src/transport/workers/worker_chat_wire.blood:258  host_blood.worker_chat_wire
[error unused-type] apps/host-blood/src/transport/__test__/codemode_artifacts_wire_tests.blood:26  host_blood.CawErrorReply
[error unused-type] apps/host-blood/src/transport/__test__/codemode_artifacts_wire_tests.blood:32  host_blood.CawErrorBody
[error unused-type] apps/host-blood/src/transport/__test__/mission_inventory_wire_tests.blood:204  host_blood.MiErrorBody
[error unused-type] apps/host-blood/src/transport/__test__/mission_inventory_wire_tests.blood:209  host_blood.MiErrorReply
[error unused-type] apps/host-blood/src/transport/recovery/workspace_recovery_worker.blood:143  host_blood.WrcEffect
[warn unused-const] apps/host-blood/src/transport/__test__/assessment_runtime_tests.blood:34  host_blood.AR_M_CANDIDATE
[warn unused-const] apps/host-blood/src/transport/__test__/explore_report_wire_tests.blood:6  host_blood.ERW_OTHER
[warn unused-const] apps/host-blood/src/transport/__test__/mission_inventory_wire_tests.blood:21  host_blood.MI_CONVERSATION
[warn unused-const] apps/host-blood/src/transport/__test__/mission_inventory_wire_tests.blood:22  host_blood.MI_ATTEMPT
[warn unused-const] apps/host-blood/src/transport/__test__/workspace_recovery_leader_tests.blood:10  host_blood.LDR_NEXT
[warn unused-const] apps/host-blood/src/transport/__test__/workspace_recovery_leader_tests.blood:11  host_blood.LDR_PROJECT
```

## Checks

1. Verify zero references with `rg -n` for each symbol before deleting.
2. Run `cd apps/host-blood && nix develop ../.. -c blood check --all-errors` until `ok: check` (stop and report if only cross-lane errors remain).
3. Return the 5-section handoff from [README.md](README.md#5-worker-handoff-format-required).
