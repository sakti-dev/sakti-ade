# Hashline diagnostics and retry state

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/toolkits/workspace/hashline_diagnostics.blood` | Keep `hashline_next_noop`. Implement bounded consecutive state keyed by canonical path and exact payload identity. |
| `apps/host-blood/src/toolkits/workspace/hashline_read.blood` | Own snapshot state changes needed for diagnostics and reset. Keep session ownership and per-path boundaries. |
| `apps/host-blood/src/toolkits/workspace/hashline_tool.blood` | Record the context shown by `UnseenLines`, return the correct no-op diagnostic and reset counts after success. Keep compare-and-swap persistence. |
| `crates/hashline-edit/src/store.rs` and `crates/hashline-edit/src/modes/hashline/mod.rs` | Match `record_noop`, `reset_noop`, `assert_seen_lines` and the third-repeat diagnostic. |

Own these files and focused tests. Do not edit the parser module owned by
the stale-anchor lane. Cover first and third identical no-op, changed
payload, reset, isolation and unseen-line retry. The current Restricted
approval is consumed before filesystem dispatch. Report the exact seam
the parent must use to handle a no-effect refusal. The stateful starter
uses a direct transcription of the Rust rule. No typed translation used.
