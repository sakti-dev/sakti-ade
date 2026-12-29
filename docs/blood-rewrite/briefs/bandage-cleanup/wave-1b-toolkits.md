# Wave 1B — Toolkits Dead Code Cleanup

Shared guide: [README.md](README.md)

| Artifact | What to use |
| --- | --- |
| Shared guide | `docs/blood-rewrite/briefs/bandage-cleanup/README.md` — deletion safety rules, Blood `0.0.25` traps, verification loop, 5-section handoff. |
| Assigned scope | `apps/host-blood/src/toolkits/**` |
| Target count | 64 exact `bandage 0.2.2` findings below (baseline `apps/host-blood/src`). |

## Lane-Specific Notes

- Many `*_SQL` constants in `codemode/` and `subagents/` may be leftovers from the `pkg/sql` migration. Verify with `rg` that none are referenced anywhere in `apps/` before deleting.
- `RuntimeLimits.{memory_limit_bytes, stack_limit_bytes, max_result_bytes}` in `codemode/contract.blood` are `unused-field`: check all struct-literal initializers repo-wide first. If any initializer is outside `src/toolkits/**`, leave that field intact and list the external `file:line` sites in Section 4.
- Keep `ProcessRuntime.Observed` and all Code Mode observer hooks intact.

## Exact Targets

```text
[error unused-function] apps/host-blood/src/toolkits/codemode/__test__/assessment_acp_tests.blood:59  host_blood.toolkits.codemode.aacp_exec
[error unused-function] apps/host-blood/src/toolkits/codemode/approvals.blood:380     host_blood.toolkits.codemode.approval_opt_cell_u32
[error unused-function] apps/host-blood/src/toolkits/codemode/approvals.blood:915     host_blood.toolkits.codemode.pending_turn_approval_tx
[error unused-function] apps/host-blood/src/toolkits/codemode/frame.blood:69          host_blood.toolkits.codemode.c_next_field
[error unused-function] apps/host-blood/src/toolkits/codemode/frame.blood:278         host_blood.toolkits.codemode.c_as_bool
[error unused-function] apps/host-blood/src/toolkits/codemode/frame.blood:282         host_blood.toolkits.codemode.c_as_f64
[error unused-function] apps/host-blood/src/toolkits/scripts/__test__/manage_tool_tests.blood:189  host_blood.toolkits.scripts.mt_discovery
[error unused-function] apps/host-blood/src/toolkits/subagents/dispatch.blood:20      host_blood.toolkits.subagents.preset_key
[error unused-function] apps/host-blood/src/toolkits/subagents/dispatch.blood:205     host_blood.toolkits.subagents.error_message
[error unused-function] apps/host-blood/src/toolkits/worker_observation/__test__/observation_tests.blood:162  host_blood.toolkits.worker_observation.t_num
[error unused-function] apps/host-blood/src/toolkits/worker_observation/observe.blood:98  host_blood.toolkits.worker_observation.ob_i64
[error unused-function] apps/host-blood/src/toolkits/workspace/canonical_edit.blood:647  host_blood.toolkits.workspace.workspace_edit
[error unused-function] apps/host-blood/src/toolkits/workspace/hashline_edit.blood:72  host_blood.toolkits.workspace.format_hashline_replace_header
[error unused-function] apps/host-blood/src/toolkits/workspace/hashline_edit.blood:76  host_blood.toolkits.workspace.format_hashline_cut_header
[error unused-function] apps/host-blood/src/toolkits/workspace/hashline_edit.blood:723  host_blood.toolkits.workspace.payload_has_nonblank
[error unused-function] apps/host-blood/src/toolkits/workspace/hashline_edit.blood:1413  host_blood.toolkits.workspace.apply_single_file_edit_with_snapshot
[error unused-function] apps/host-blood/src/toolkits/workspace/hashline_tool.blood:59  host_blood.toolkits.workspace.workspace_hashline_edit_with_admission
[error unused-function] apps/host-blood/src/toolkits/workspace/pinned_scan.blood:19   host_blood.toolkits.workspace.pinned_scan_listing
[error unused-const] apps/host-blood/src/toolkits/codemode/assessment_acp.blood:34  host_blood.toolkits.codemode.ASSESSMENT_CURRENT_SQL
[error unused-const] apps/host-blood/src/toolkits/codemode/assessment_acp.blood:42  host_blood.toolkits.codemode.ASSESSMENT_SUBMISSION_SQL
[error unused-const] apps/host-blood/src/toolkits/codemode/assessment_acp.blood:46  host_blood.toolkits.codemode.ASSESSMENT_APPEND_PARTIAL_SQL
[error unused-const] apps/host-blood/src/toolkits/codemode/assessment_settlement.blood:65  host_blood.toolkits.codemode.SETTLEMENT_ATTEMPT_SQL
[error unused-const] apps/host-blood/src/toolkits/codemode/assessment_settlement.blood:74  host_blood.toolkits.codemode.SETTLEMENT_ADVISORY_SQL
[error unused-const] apps/host-blood/src/toolkits/codemode/assessment_settlement.blood:78  host_blood.toolkits.codemode.SETTLEMENT_UPDATE_SQL
[error unused-const] apps/host-blood/src/toolkits/codemode/assessment_submission.blood:70  host_blood.toolkits.codemode.ASSESSMENT_SUBMIT_SQL
[error unused-const] apps/host-blood/src/toolkits/codemode/conversation_store.blood:4  host_blood.toolkits.codemode.STORE_SNAPSHOT_SQL
[error unused-const] apps/host-blood/src/toolkits/codemode/conversation_store.blood:7  host_blood.toolkits.codemode.STORE_WRITE_SQL
[error unused-const] apps/host-blood/src/toolkits/codemode/conversation_store.blood:12  host_blood.toolkits.codemode.STORE_SIZE_SQL
[error unused-const] apps/host-blood/src/toolkits/codemode/conversation_store.blood:16  host_blood.toolkits.codemode.STORE_DELETE_SQL
[error unused-const] apps/host-blood/src/toolkits/codemode/frame.blood:8           host_blood.toolkits.codemode.DEFAULT_TIMEOUT_MS
[error unused-const] apps/host-blood/src/toolkits/scripts/runs.blood:37            host_blood.toolkits.scripts.DB_BUSY_MS
[error unused-const] apps/host-blood/src/toolkits/subagents/journal.blood:10       host_blood.toolkits.subagents.CURRENT_ATTEMPT_SQL
[error unused-const] apps/host-blood/src/toolkits/subagents/witness_recovery.blood:230  host_blood.toolkits.subagents.WITNESS_CANDIDATE_SQL
[error unused-const] apps/host-blood/src/toolkits/subagents/witness_recovery.blood:243  host_blood.toolkits.subagents.WITNESS_CANDIDATE_IDS_SQL
[error unused-const] apps/host-blood/src/toolkits/subagents/witness_recovery.blood:252  host_blood.toolkits.subagents.WITNESS_NO_EFFECTS_SQL
[error unused-const] apps/host-blood/src/toolkits/workspace/web_fetch.blood:12     host_blood.toolkits.workspace.MIN_MAX_CHARS
[error unused-const] apps/host-blood/src/toolkits/workspace/web_fetch.blood:13     host_blood.toolkits.workspace.MAX_MAX_CHARS
[error unused-const] apps/host-blood/src/toolkits/workspace/web_fetch.blood:15     host_blood.toolkits.workspace.MIN_TIMEOUT_MS
[warn unused-const] apps/host-blood/src/toolkits/codemode/assessment_recovery.blood:121  host_blood.toolkits.codemode.AR_LOAD_SQL
[warn unused-const] apps/host-blood/src/toolkits/codemode/assessment_recovery.blood:129  host_blood.toolkits.codemode.AR_VISIBLE_IDS_SQL
[warn unused-const] apps/host-blood/src/toolkits/codemode/assessment_recovery.blood:152  host_blood.toolkits.codemode.AR_REQUEST_TARGETS_SQL
[warn unused-const] apps/host-blood/src/toolkits/codemode/assessment_recovery.blood:155  host_blood.toolkits.codemode.AR_CACHED_RECEIPT_SQL
[warn unused-const] apps/host-blood/src/toolkits/codemode/assessment_recovery.blood:159  host_blood.toolkits.codemode.AR_INSERT_RESULT_SQL
[warn unused-const] apps/host-blood/src/toolkits/codemode/assessment_recovery.blood:163  host_blood.toolkits.codemode.AR_INSERT_SUCCESSOR_SQL
[warn unused-const] apps/host-blood/src/toolkits/codemode/assessment_recovery.blood:167  host_blood.toolkits.codemode.AR_SET_ACTIVE_SQL
[warn unused-const] apps/host-blood/src/toolkits/codemode/codedb_backend.blood:23  host_blood.toolkits.codemode.CODEDB_GIT_META_BYTES
[warn unused-const] apps/host-blood/src/toolkits/codemode/durable_runs.blood:49   host_blood.toolkits.codemode.DURABLE_RUN_NEXT_ORDINAL_SQL
[warn unused-const] apps/host-blood/src/toolkits/codemode/durable_runs.blood:54   host_blood.toolkits.codemode.DURABLE_RUN_INSERT_SQL
[warn unused-const] apps/host-blood/src/toolkits/codemode/durable_runs.blood:58   host_blood.toolkits.codemode.DURABLE_RUN_SETTLE_SQL
[warn unused-const] apps/host-blood/src/toolkits/codemode/durable_runs.blood:64   host_blood.toolkits.codemode.DURABLE_RUN_INTERRUPT_SQL
[warn unused-const] apps/host-blood/src/toolkits/codemode/durable_runs.blood:68   host_blood.toolkits.codemode.DURABLE_RUN_INTERRUPT_WITH_APPROVALS_SQL
[warn unused-const] apps/host-blood/src/toolkits/subagents/journal.blood:28       host_blood.toolkits.subagents.JOURNAL_DEDUP_SQL
[warn unused-const] apps/host-blood/src/toolkits/subagents/journal.blood:32       host_blood.toolkits.subagents.JOURNAL_COUNT_SQL
[warn unused-const] apps/host-blood/src/toolkits/subagents/journal.blood:35       host_blood.toolkits.subagents.JOURNAL_OPEN_BACKGROUND_SQL
[warn unused-const] apps/host-blood/src/toolkits/subagents/journal.blood:40       host_blood.toolkits.subagents.JOURNAL_OWNER_SQL
[warn unused-const] apps/host-blood/src/toolkits/subagents/journal.blood:45       host_blood.toolkits.subagents.JOURNAL_CLAIM_SQL
[warn unused-const] apps/host-blood/src/toolkits/subagents/journal.blood:53       host_blood.toolkits.subagents.JOURNAL_SETTLE_ROW_SQL
[warn unused-const] apps/host-blood/src/toolkits/subagents/journal.blood:61       host_blood.toolkits.subagents.JOURNAL_RECOVER_SQL
[warn unused-const] apps/host-blood/src/toolkits/subagents/witness_recovery.blood:104  host_blood.toolkits.subagents.WITNESS_CACHED_RECEIPT_SQL
[warn unused-const] apps/host-blood/src/toolkits/subagents/witness_recovery.blood:108  host_blood.toolkits.subagents.WITNESS_REQUEST_MEMBERSHIP_SQL
[warn unused-const] apps/host-blood/src/toolkits/workspace/git_evidence.blood:26  host_blood.toolkits.workspace.GIT_MAX_BLOB_BYTES
[warn unused-field] apps/host-blood/src/toolkits/codemode/contract.blood:85       host_blood.toolkits.codemode.RuntimeLimits.memory_limit_bytes
[warn unused-field] apps/host-blood/src/toolkits/codemode/contract.blood:86       host_blood.toolkits.codemode.RuntimeLimits.stack_limit_bytes
[warn unused-field] apps/host-blood/src/toolkits/codemode/contract.blood:88       host_blood.toolkits.codemode.RuntimeLimits.max_result_bytes
```

## Checks

1. Verify zero references with `rg -n` for each symbol before deleting.
2. Run `cd apps/host-blood && nix develop ../.. -c blood check --all-errors` until `ok: check` (stop and report if only cross-lane errors remain).
3. Return the 5-section handoff from [README.md](README.md#5-worker-handoff-format-required).
