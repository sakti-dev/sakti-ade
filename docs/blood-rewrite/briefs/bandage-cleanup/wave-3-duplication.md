# Wave 3 — Cross-Domain `duplicate-function` & `namespace-cycle`

Shared guide: [README.md](README.md)

> **Run this wave ONLY after Waves 1 and 2 are merged and committed**, then re-run `bandage --top 0 --fail-on never apps/host-blood/src` so line numbers are fresh and deleted dead functions are already gone.

## Recommended Shared Leaf Helpers (Zero Host Dependencies)

Create small leaf modules under `apps/host-blood/src/util/` (zero imports from domain namespaces, so **zero** new cycle edges):

1. `src/util/git.blood` — consolidate the highest-impact duplicates first:
   - `git_program` (3 copies)
   - `git_environment` (9 copies!)
   - `without_final_newline` (9 copies!)
2. `src/db/conn.blood` — reuse existing `sql_opt_text` (duplicated as `approval_opt_val` and any others surviving Waves 1–2).
3. Check `src/agents/codemode_bridge.blood:228` ↔ `src/toolkits/codemode/assessment_acp.blood:28` for the single `namespace-cycle` warning: moving shared constants like `MAX_FRAME_BYTES` into a leaf module (or `src/util/`) breaks the `host_blood.agents -> host_blood.toolkits.codemode` edge.

## Baseline Inventory (47 `duplicate-function` groups + 1 `namespace-cycle`)

```text
[warn namespace-cycle] apps/host-blood/src/agents/codemode_bridge.blood:228  host_blood.agents -> host_blood.toolkits.codemode -> host_blood.agents, in a knot of 25 namespaces
    apps/host-blood/src/agents/codemode_bridge.blood:228  host_blood.agents uses host_blood.toolkits.codemode.MAX_FRAME_BYTES
    apps/host-blood/src/toolkits/codemode/assessment_acp.blood:28  host_blood.toolkits.codemode uses host_blood.agents.Exchange
[warn duplicate-function] apps/host-blood/src/agents/preferences.blood:194-202          the same function as `host_blood.agents.profiles_require_existing` at apps/host-blood/src/agents/profiles.blood:535
    apps/host-blood/src/agents/profiles.blood:535-543  host_blood.agents.profiles_require_existing
[warn duplicate-function] apps/host-blood/src/agents/profiles.blood:140-149             the same function as `host_blood.workers.pi_valid_byte` at apps/host-blood/src/workers/capabilities.blood:459
    apps/host-blood/src/workers/capabilities.blood:459-468  host_blood.workers.pi_valid_byte
[warn duplicate-function] apps/host-blood/src/db/conn.blood:46-51                       the same function as `host_blood.toolkits.codemode.approval_opt_val` at apps/host-blood/src/toolkits/codemode/approvals.blood:387
    apps/host-blood/src/toolkits/codemode/approvals.blood:387-392  host_blood.toolkits.codemode.approval_opt_val
[warn duplicate-function] apps/host-blood/src/harnesses/credential_store.blood:248-250  the same function as `host_blood.toolkits.codemode.unlink_quiet` at apps/host-blood/src/toolkits/codemode/artifact_publish.blood:241
    apps/host-blood/src/toolkits/codemode/artifact_publish.blood:241-243  host_blood.toolkits.codemode.unlink_quiet
[warn duplicate-function] apps/host-blood/src/harnesses/installation.blood:229-234      the same function as `host_blood.toolkits.subagents.path_within` at apps/host-blood/src/toolkits/subagents/dispatch.blood:350
    apps/host-blood/src/toolkits/subagents/dispatch.blood:350-355  host_blood.toolkits.subagents.path_within
[warn duplicate-function] apps/host-blood/src/missions/approval/approval.blood:1430-1443  the same function as `host_blood.plan.ev_git_program` at apps/host-blood/src/plan/exploration_evidence.blood:319, and 1 more
    apps/host-blood/src/plan/exploration_evidence.blood:319-330  host_blood.plan.ev_git_program
    apps/host-blood/src/transport/missions/specify_subagent_pins.blood:222-235  host_blood.sp_git_program
[warn duplicate-function] apps/host-blood/src/missions/approval/approval.blood:1455-1469  the same function as `host_blood.missions.specify.ref_git_environment` at apps/host-blood/src/missions/specify/references.blood:934, and 7 more
    apps/host-blood/src/missions/specify/references.blood:934-948  host_blood.missions.specify.ref_git_environment
    apps/host-blood/src/missions/verify/pinned_evidence.blood:241-255  host_blood.missions.verify.pe_env
    apps/host-blood/src/missions/workspace_views.blood:823-837  host_blood.missions.workspace.ws_git_environment
    apps/host-blood/src/plan/exploration_evidence.blood:356-370  host_blood.plan.ev_git_environment
    apps/host-blood/src/plan/exploration_pins.blood:116-130  host_blood.plan.pins_git_environment
    apps/host-blood/src/projects/checkout.blood:178-192  host_blood.projects.git_environment
    apps/host-blood/src/toolkits/codemode/codedb_backend.blood:986-1000  host_blood.toolkits.codemode.cb_git_env
    apps/host-blood/src/transport/missions/specify_subagent_pins.blood:206-220  host_blood.sp_git_environment
[warn duplicate-function] apps/host-blood/src/missions/approval/approval.blood:1493-1499  the same function as `host_blood.missions.integration.without_final_newline` at apps/host-blood/src/missions/integration/git.blood:490, and 7 more
    apps/host-blood/src/missions/integration/git.blood:490-496  host_blood.missions.integration.without_final_newline
    apps/host-blood/src/missions/merge/git.blood:752-758  host_blood.missions.merge.mg_without_newline
    apps/host-blood/src/missions/verify/multi_verify.blood:911-915  host_blood.missions.verify.mv_without_newline
    apps/host-blood/src/missions/workspace_views.blood:862-866  host_blood.missions.workspace.ws_without_newline
    apps/host-blood/src/plan/exploration_evidence.blood:403-407  host_blood.plan.ev_without_newline
    apps/host-blood/src/projects/checkout.blood:207-213  host_blood.projects.without_final_newline
    apps/host-blood/src/projects/onboarding/review.blood:885-891  host_blood.projects.onboarding.without_final_newline
    apps/host-blood/src/projects/workspace_views.blood:282-286  host_blood.projects.view_without_newline
[warn duplicate-function] apps/host-blood/src/missions/approval/approval.blood:1501-1515  the same function as `host_blood.projects.view_full_oid` at apps/host-blood/src/projects/workspace_views.blood:288
    apps/host-blood/src/projects/workspace_views.blood:288-298  host_blood.projects.view_full_oid
[warn duplicate-function] apps/host-blood/src/missions/approval/permission_preference.blood:25-32  the same function as `host_blood.plan.permission_mode_from_label` at apps/host-blood/src/plan/permission_mode.blood:24, and 2 more
    apps/host-blood/src/plan/permission_mode.blood:24-31  host_blood.plan.permission_mode_from_label
    apps/host-blood/src/workers/attempt_details/store.blood:499-506  host_blood.workers.attempt_details.ad_mode_from_label
    apps/host-blood/src/workers/permission_store.blood:121-128  host_blood.workers.ps_mode_from_label
[warn duplicate-function] apps/host-blood/src/missions/build/freeze.blood:92-98         the same function as `host_blood.missions.build.table_exists_sql` at apps/host-blood/src/missions/build/preview.blood:345
    apps/host-blood/src/missions/build/preview.blood:345-351  host_blood.missions.build.table_exists_sql
[warn duplicate-function] apps/host-blood/src/missions/integration/git.blood:213-220    the same function as `host_blood.workers.wk_has` at apps/host-blood/src/workers/__test__/fixtures.blood:122, and 1 more
    apps/host-blood/src/workers/__test__/fixtures.blood:122-129  host_blood.workers.wk_has
    apps/host-blood/src/workers/restricted_launch.blood:257-264  host_blood.workers.contains_str
[warn duplicate-function] apps/host-blood/src/missions/integration/git.blood:465-472    the same function as `host_blood.projects.onboarding.discard` at apps/host-blood/src/projects/onboarding/review.blood:848, and 2 more
    apps/host-blood/src/projects/onboarding/review.blood:848-855  host_blood.projects.onboarding.discard
    apps/host-blood/src/toolkits/workspace/git_evidence.blood:881-888  host_blood.toolkits.workspace.ge_discard
    apps/host-blood/src/workers/checkpoint.blood:754-761  host_blood.workers.ck_discard
[warn duplicate-function] apps/host-blood/src/missions/integration/git.blood:482-487    the same function as `host_blood.missions.merge.mg_text_of` at apps/host-blood/src/missions/merge/git.blood:744, and 1 more
    apps/host-blood/src/missions/merge/git.blood:744-749  host_blood.missions.merge.mg_text_of
    apps/host-blood/src/missions/verify/multi_verify.blood:904-909  host_blood.missions.verify.mv_text_of
[warn duplicate-function] apps/host-blood/src/missions/integration/git.blood:519-533    the same function as `host_blood.missions.merge.mg_full_oid` at apps/host-blood/src/missions/merge/git.blood:779, and 3 more
    apps/host-blood/src/missions/merge/git.blood:779-793  host_blood.missions.merge.mg_full_oid
    apps/host-blood/src/missions/verify/multi_verify.blood:921-931  host_blood.missions.verify.mv_full_oid
    apps/host-blood/src/projects/checkout.blood:232-246  host_blood.projects.full_oid
    apps/host-blood/src/projects/onboarding/review.blood:974-988  host_blood.projects.onboarding.full_oid
[warn duplicate-function] apps/host-blood/src/missions/lifecycle/handoff.blood:90-95    the same function as `host_blood.missions.lifecycle.lc_rows_tx` at apps/host-blood/src/missions/lifecycle/lifecycle.blood:1445, and 10 more
    apps/host-blood/src/missions/lifecycle/lifecycle.blood:1445-1450  host_blood.missions.lifecycle.lc_rows_tx
    apps/host-blood/src/missions/specify/sqlite.blood:24-29  host_blood.missions.specify.sql_rows_tx
    apps/host-blood/src/toolkits/codemode/approvals.blood:325-334  host_blood.toolkits.codemode.approval_rows_tx
    apps/host-blood/src/transport/recovery/workspace_recovery_captain.blood:149-154  host_blood.cp_rows_tx
    apps/host-blood/src/transport/recovery/workspace_recovery_leader.blood:243-248  host_blood.leader_rows_tx
    apps/host-blood/src/transport/recovery/workspace_recovery_onboarding.blood:226-231  host_blood.ob_rows_tx
    apps/host-blood/src/transport/recovery/workspace_recovery_subagent.blood:232-237  host_blood.sgr_rows_tx
    apps/host-blood/src/transport/recovery/workspace_recovery_verify.blood:53-58  host_blood.verify_rows_tx
    apps/host-blood/src/transport/recovery/workspace_recovery_wire.blood:265-270  host_blood.wr_rows_tx
    apps/host-blood/src/transport/recovery/workspace_recovery_worker.blood:152-157  host_blood.wrc_rows_tx
    apps/host-blood/src/transport/workers/worker_coordination_runtime.blood:37-42  host_blood.wcr_rows_tx
[warn duplicate-function] apps/host-blood/src/missions/lifecycle/handoff.blood:97-102   the same function as `host_blood.missions.lifecycle.lc_exec_tx` at apps/host-blood/src/missions/lifecycle/lifecycle.blood:1452, and 8 more
    apps/host-blood/src/missions/lifecycle/lifecycle.blood:1452-1457  host_blood.missions.lifecycle.lc_exec_tx
    apps/host-blood/src/missions/specify/sqlite.blood:38-43  host_blood.missions.specify.sql_exec_tx
    apps/host-blood/src/toolkits/codemode/approvals.blood:336-345  host_blood.toolkits.codemode.approval_exec_tx
    apps/host-blood/src/transport/recovery/workspace_recovery_captain.blood:156-161  host_blood.cp_exec_tx
    apps/host-blood/src/transport/recovery/workspace_recovery_leader.blood:250-255  host_blood.leader_exec_tx
    apps/host-blood/src/transport/recovery/workspace_recovery_onboarding.blood:233-238  host_blood.ob_exec_tx
    apps/host-blood/src/transport/recovery/workspace_recovery_subagent.blood:239-244  host_blood.sgr_exec_tx
    apps/host-blood/src/transport/recovery/workspace_recovery_wire.blood:272-277  host_blood.wr_exec_tx
    apps/host-blood/src/transport/recovery/workspace_recovery_worker.blood:159-164  host_blood.wrc_exec_tx
[warn duplicate-function] apps/host-blood/src/missions/lifecycle/handoff.blood:112-116  the same function as `host_blood.missions.lifecycle.lc_val_at` at apps/host-blood/src/missions/lifecycle/lifecycle.blood:1467, and 8 more
    apps/host-blood/src/missions/lifecycle/lifecycle.blood:1467-1471  host_blood.missions.lifecycle.lc_val_at
    apps/host-blood/src/transport/recovery/workspace_recovery_captain.blood:163-167  host_blood.cp_val_at
    apps/host-blood/src/transport/recovery/workspace_recovery_leader.blood:257-261  host_blood.leader_val_at
    apps/host-blood/src/transport/recovery/workspace_recovery_onboarding.blood:240-244  host_blood.ob_val_at
    apps/host-blood/src/transport/recovery/workspace_recovery_subagent.blood:246-250  host_blood.sgr_val_at
    apps/host-blood/src/transport/recovery/workspace_recovery_verify.blood:60-64  host_blood.verify_val_at
    apps/host-blood/src/transport/recovery/workspace_recovery_wire.blood:279-283  host_blood.wr_val_at
    apps/host-blood/src/transport/recovery/workspace_recovery_worker.blood:166-170  host_blood.wrc_val_at
    apps/host-blood/src/transport/workers/worker_coordination_runtime.blood:51-55  host_blood.wcr_val_at
[warn duplicate-function] apps/host-blood/src/missions/lifecycle/handoff.blood:164-172  the same function as `host_blood.missions.lifecycle.lc_table_exists` at apps/host-blood/src/missions/lifecycle/lifecycle.blood:1473
    apps/host-blood/src/missions/lifecycle/lifecycle.blood:1473-1481  host_blood.missions.lifecycle.lc_table_exists
[warn duplicate-function] apps/host-blood/src/missions/merge/git.blood:537-542          the same function as `host_blood.projects.onboarding.fs_present` at apps/host-blood/src/projects/onboarding/review.blood:837
    apps/host-blood/src/projects/onboarding/review.blood:837-842  host_blood.projects.onboarding.fs_present
[warn duplicate-function] apps/host-blood/src/missions/specify/leader_control.blood:237-242  the same function as `host_blood.missions.delivery.ladj_option_key` at apps/host-blood/src/missions/work_slices/leader_adjustment.blood:453, and 2 more
    apps/host-blood/src/missions/work_slices/leader_adjustment.blood:453-458  host_blood.missions.delivery.ladj_option_key
    apps/host-blood/src/workers/chat.blood:434-439  host_blood.workers.wc_option_key
    apps/host-blood/src/workers/recovery_notice_store.blood:921-930  host_blood.workers.rn_option_key
[warn duplicate-function] apps/host-blood/src/missions/specify/run.blood:680-687        the same function as `host_blood.missions.specify.contains` at apps/host-blood/src/missions/specify/validation.blood:343, and 2 more
    apps/host-blood/src/missions/specify/validation.blood:343-350  host_blood.missions.specify.contains
    apps/host-blood/src/missions/work_slices/adjustment.blood:626-633  host_blood.missions.delivery.adjust_contains
    apps/host-blood/src/missions/work_slices/multi_scheduler.blood:768-775  host_blood.missions.delivery.member_contains
[warn duplicate-function] apps/host-blood/src/missions/specify/run.blood:1204-1207      the same function as `host_blood.missions.verify.verify_code_db_available` at apps/host-blood/src/missions/verify/codedb_access.blood:5
    apps/host-blood/src/missions/verify/codedb_access.blood:5-8  host_blood.missions.verify.verify_code_db_available
[warn duplicate-function] apps/host-blood/src/missions/specify/sqlite.blood:17-22       the same function as `host_blood.wr_rows_auto` at apps/host-blood/src/transport/recovery/workspace_recovery_wire.blood:258
    apps/host-blood/src/transport/recovery/workspace_recovery_wire.blood:258-263  host_blood.wr_rows_auto
[warn duplicate-function] apps/host-blood/src/missions/specify/sqlite.blood:53-56       the same function as `host_blood.toolkits.codemode.approval_val_at` at apps/host-blood/src/toolkits/codemode/approvals.blood:354
    apps/host-blood/src/toolkits/codemode/approvals.blood:354-357  host_blood.toolkits.codemode.approval_val_at
[warn duplicate-function] apps/host-blood/src/missions/specify/takeover_access.blood:434-441  the same function as `host_blood.toolkits.codemode.parse_approval_mode` at apps/host-blood/src/toolkits/codemode/approvals.blood:251
    apps/host-blood/src/toolkits/codemode/approvals.blood:251-258  host_blood.toolkits.codemode.parse_approval_mode
[warn duplicate-function] apps/host-blood/src/missions/verify/chat.blood:190-195        the same function as `host_blood.missions.delivery.ladj_table_exists_tx` at apps/host-blood/src/missions/work_slices/leader_adjustment.blood:202
    apps/host-blood/src/missions/work_slices/leader_adjustment.blood:202-207  host_blood.missions.delivery.ladj_table_exists_tx
[warn duplicate-function] apps/host-blood/src/missions/verify/chat.blood:201-207        the same function as `host_blood.captain_project_label` at apps/host-blood/src/transport/plan/captain_projects.blood:48
    apps/host-blood/src/transport/plan/captain_projects.blood:48-54  host_blood.captain_project_label
[warn duplicate-function] apps/host-blood/src/missions/workspace_views.blood:803-807    the same function as `host_blood.plan.pins_git_is_file` at apps/host-blood/src/plan/exploration_pins.blood:147, and 2 more
    apps/host-blood/src/plan/exploration_pins.blood:147-151  host_blood.plan.pins_git_is_file
    apps/host-blood/src/projects/checkout.blood:154-158  host_blood.projects.git_is_file
    apps/host-blood/src/projects/clone.blood:149-153  host_blood.projects.clone_git_is_file
[warn duplicate-function] apps/host-blood/src/plan/turns.blood:226-232                  the same function as `host_blood.projects.onboarding.now_ms` at apps/host-blood/src/projects/onboarding/session.blood:368, and 1 more
    apps/host-blood/src/projects/onboarding/session.blood:368-374  host_blood.projects.onboarding.now_ms
    apps/host-blood/src/toolkits/codemode/approvals.blood:317-323  host_blood.toolkits.codemode.approval_now_ms
[warn duplicate-function] apps/host-blood/src/skills/delivery.blood:306-313             the same function as `host_blood.skills.lbl` at apps/host-blood/src/skills/install.blood:1149, and 1 more
    apps/host-blood/src/skills/install.blood:1149-1156  host_blood.skills.lbl
    apps/host-blood/src/skills/workflow.blood:151-158  host_blood.skills.workflow_role_label
[warn duplicate-function] apps/host-blood/src/skills/delivery.blood:407-414             the same function as `host_blood.skills.role_scope_allows` at apps/host-blood/src/skills/role_glue.blood:33
    apps/host-blood/src/skills/role_glue.blood:33-40  host_blood.skills.role_scope_allows
[warn duplicate-function] apps/host-blood/src/skills/install.blood:921-929              the same function as `host_blood.skills.role_item_order` at apps/host-blood/src/skills/role_glue.blood:62
    apps/host-blood/src/skills/role_glue.blood:62-68  host_blood.skills.role_item_order
[warn duplicate-function] apps/host-blood/src/toolkits/codemode/assessment_recovery.blood:222-225  the same function as `host_blood.toolkits.subagents.wr_uuid` at apps/host-blood/src/toolkits/subagents/witness_recovery.blood:301
    apps/host-blood/src/toolkits/subagents/witness_recovery.blood:301-304  host_blood.toolkits.subagents.wr_uuid
[warn duplicate-function] apps/host-blood/src/toolkits/codemode/codedb.blood:524-530    the same function as `host_blood.toolkits.codemode.cb_split_path` at apps/host-blood/src/toolkits/codemode/codedb_backend.blood:180
    apps/host-blood/src/toolkits/codemode/codedb_backend.blood:180-186  host_blood.toolkits.codemode.cb_split_path
[warn duplicate-function] apps/host-blood/src/toolkits/codemode/codedb.blood:538-542    the same function as `host_blood.toolkits.workspace.under` at apps/host-blood/src/toolkits/workspace/paths.blood:53
    apps/host-blood/src/toolkits/workspace/paths.blood:53-61  host_blood.toolkits.workspace.under
[warn duplicate-function] apps/host-blood/src/toolkits/scripts/manage_tool.blood:247-256  the same function as `host_blood.toolkits.scripts.runs_state_label` at apps/host-blood/src/toolkits/scripts/runs.blood:71
    apps/host-blood/src/toolkits/scripts/runs.blood:71-80  host_blood.toolkits.scripts.runs_state_label
[warn duplicate-function] apps/host-blood/src/toolkits/subagents/dispatch.blood:34-36   the same function as `host_blood.workers.coord_field_valid` at apps/host-blood/src/workers/coordination.blood:407
    apps/host-blood/src/workers/coordination.blood:407-409  host_blood.workers.coord_field_valid
[warn duplicate-function] apps/host-blood/src/toolkits/workspace/bash.blood:721-733     the same function as `host_blood.worker_bash_bytes_eq` at apps/host-blood/src/transport/workers/worker_bash.blood:198
    apps/host-blood/src/transport/workers/worker_bash.blood:198-206  host_blood.worker_bash_bytes_eq
[warn duplicate-function] apps/host-blood/src/toolkits/workspace/canonical_edit.blood:442-452  the same function as `host_blood.toolkits.workspace.cp_hunk_range` at apps/host-blood/src/toolkits/workspace/canonical_patch.blood:1745
    apps/host-blood/src/toolkits/workspace/canonical_patch.blood:1745-1755  host_blood.toolkits.workspace.cp_hunk_range
[warn duplicate-function] apps/host-blood/src/toolkits/workspace/canonical_patch.blood:72-77  the same function as `host_blood.toolkits.workspace.strip_cr` at apps/host-blood/src/toolkits/workspace/hashline_edit.blood:525
    apps/host-blood/src/toolkits/workspace/hashline_edit.blood:525-530  host_blood.toolkits.workspace.strip_cr
[warn duplicate-function] apps/host-blood/src/toolkits/workspace/git_evidence.blood:960-970  the same function as `host_blood.toolkits.workspace.ps_full_oid` at apps/host-blood/src/toolkits/workspace/pinned_scan.blood:487, and 2 more
    apps/host-blood/src/toolkits/workspace/pinned_scan.blood:487-497  host_blood.toolkits.workspace.ps_full_oid
    apps/host-blood/src/transport/recovery/workspace_recovery_worker.blood:329-339  host_blood.wrc_git_oid
    apps/host-blood/src/workers/checkpoint.blood:247-257  host_blood.workers.ck_full_oid
[warn duplicate-function] apps/host-blood/src/toolkits/workspace/pinned_scan.blood:481-485  the same function as `host_blood.workers.ck_trim_line` at apps/host-blood/src/workers/checkpoint.blood:241
    apps/host-blood/src/workers/checkpoint.blood:241-245  host_blood.workers.ck_trim_line
[warn duplicate-function] apps/host-blood/src/transport/chat_stream_wire.blood:53-60    the same function as `host_blood.verify_follow_digits` at apps/host-blood/src/transport/missions/verify_chat_wire.blood:64, and 1 more
    apps/host-blood/src/transport/missions/verify_chat_wire.blood:64-71  host_blood.verify_follow_digits
    apps/host-blood/src/transport/workers/worker_chat_wire.blood:93-100  host_blood.worker_chat_digits
[warn duplicate-function] apps/host-blood/src/transport/codemode/codemode_artifacts_wire.blood:38-43  the same function as `host_blood.ctx_hex` at apps/host-blood/src/transport/codemode/conversation_context_wire.blood:368, and 2 more
    apps/host-blood/src/transport/codemode/conversation_context_wire.blood:368-373  host_blood.ctx_hex
    apps/host-blood/src/transport/missions/mission_inventory_wire.blood:10-15  host_blood.inv_hex
    apps/host-blood/src/transport/workers/worker_chat_wire.blood:61-66  host_blood.worker_chat_hex
[warn duplicate-function] apps/host-blood/src/transport/recovery/workspace_recovery_captain.blood:347-353  the same function as `host_blood.ob_db_error` at apps/host-blood/src/transport/recovery/workspace_recovery_onboarding.blood:278, and 1 more
    apps/host-blood/src/transport/recovery/workspace_recovery_onboarding.blood:278-284  host_blood.ob_db_error
    apps/host-blood/src/transport/recovery/workspace_recovery_wire.blood:321-327  host_blood.wr_sql_db_error
[warn duplicate-function] apps/host-blood/src/transport/recovery/workspace_recovery_captain.blood:485-487  the same function as `host_blood.ldr_sha256_str` at apps/host-blood/src/transport/recovery/workspace_recovery_leader.blood:845
    apps/host-blood/src/transport/recovery/workspace_recovery_leader.blood:845-847  host_blood.ldr_sha256_str
```
