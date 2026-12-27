# Durable script receipts

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/toolkits/codemode/durable_runs.blood` | Keep the owner, terminal status, finish and error records and ordinal SQL starter. Implement admission, one-shot settlement and startup interruption. |
| `apps/host/src/toolkits/codemode/store/{mod.rs,queries/next_run_ordinal.sql,queries/finish_run.sql}` | Preserve Rust ordinal allocation inside the writer transaction, Rust line count, terminal fields, and the running-to-terminal compare-and-set. |
| `apps/host/src/db/recovery_queries/interrupt_script_runs.sql` | Compare restart behavior and end time for retained rows. |

Use the existing Reylo tables and the scoped owner for every update.
Implement `admit_durable_run(path, owner, code, started_ms) -> u64`
returning the ordinal, `settle_durable_run(mut db, owner, finish) -> bool`
inside the caller's transaction, and
`interrupt_durable_runs(path, ended_ms) -> u64`. All return
`DurabilityError` on failure. A duplicate or foreign terminal update
must not change an existing receipt. Use existing database open policy
and do not create a parallel schema. Include focused tests for legacy
rows and interrupted restart; the parent wires the start and settle
calls and combines them with approval lease recovery. SQL transactions
have no useful typed translation.
