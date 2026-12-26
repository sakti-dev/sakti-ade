# Managed script lifecycle and retained output

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/toolkits/scripts/contract.blood` | Implement `ScriptRuns.Sqlite(path: str)`, consuming the supervisor seam `ScriptProcess`. |
| `apps/host-blood/src/toolkits/scripts/runs.blood` | Starter holds the reference 24 KiB retained-output cap. |
| `apps/host/src/toolkits/scripts/{mod,process}.rs` | Reuse live Run, stop, restart order, bounded output and cleanup semantics. |
| `apps/host-blood/src/agents/profiles.blood` and `missions/delivery/repair.blood` | Existing immediate transactions and retry patterns on the migrated DB. |

Own `apps/host-blood/src/toolkits/scripts/runs.blood` and
`toolkits/scripts/__test__/run_tests.blood`.
Treat scope_key and RunnableScript as already resolved by Host admission.
Run reuses a still-running ID. Restart reserves the operation and waits
for the old process to be reaped before starting another. Stop preserves
final output; absent runs return None. Keep the newest bounded output
and the latest run per script after restart. Recover stale live rows as
interrupted without resending a launch. Respect concurrent request
serialization per scope/script and preserve consistent state on backend
failure. Never use OS PIDs as public run identities. Do not add Rust
process code or write the shared migration; expose the SQLite schema
as SCRIPT_RUN_SQLITE_SCHEMA for the parent.

No useful typed standalone translation exists for the supervisor state
or SQLite coordinator. Use a fake ScriptProcess to prove an exact run
reuse and stop-before-start order first. Then test cleanup failure,
latest output persistence, and recovery without relaunch.

Handoff: report focused checks, what generated behavior you kept, what
took the most iteration, and what example would have helped. If no
translated body was useful, report the first runnable check.
