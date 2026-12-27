# Specify subagent Project pins

Own `apps/host-blood/src/transport/specify_subagent_pins.blood`, the grant/pin integration in `apps/host-blood/src/transport/leader_background.blood`, and their adjacent tests. Parent owns adding `subagent.run` to the Specify runner and E2E.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/transport/specify_subagent_pins.blood` | Keep `capture_specify_subagent_pin` and use it in the admitted Specify grant after membership and checkout identity are verified. |
| `apps/host-blood/src/transport/leader_background.blood` | Reuse the Build path unchanged. On restored Specify work, reopen the saved selected commit and identity. Never update the stored pin to a later HEAD. |
| `apps/host/src/missions/specify/bindings.rs` and `apps/host/src/toolkits/subagents/continuity.rs` | Match member scope, directory identity and continuation revalidation. |

Use the actual Blood Mission row shape, including older members without base_commit. Preserve General's no-worktree policy and exclude unrelated projects. Prefer the pinned turn's controlled draft if it provides the Rust-authorized mount. Document any difference that needs parent integration. Focused tests should cover later HEAD movement, a replaced checkout, and Project outside the grant. Git and SQLite adapters are manual. Report what you reused and what remains unverified.
