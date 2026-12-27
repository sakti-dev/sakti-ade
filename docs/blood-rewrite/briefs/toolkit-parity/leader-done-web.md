# Completed Mission Leader web fetch

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/specify/run.blood` | `run_completed_leader_job` already grants configured web fetch with the role web runtime. Check whether a production mismatch remains. |
| `apps/host-blood/tests/plan_to_delivery.py` | Extend the existing completed-Mission inspection fixture under `--toolkits` and reuse its fake web helper. |
| `apps/host/src/toolkits/codemode/roles.rs` and `apps/host/src/missions/specify/bindings.rs` | Check the completed Leader grant and configured discovery against Rust. |

Cover configured `web_fetch` discovery and invocation from the completed
Leader after restart. Assert the bounded result and retain the existing
write, takeover, subagent refusal and unchanged-HEAD assertions. Compare
Rust's declaration for the granted tool. If the check exposes a runtime
gap, report the exact failing branch to integration. Own only the Python
fixture. The existing fixture and runtime are the starter. Translation is
unnecessary for this verification lane. Parent runs headless E2E and commits.
