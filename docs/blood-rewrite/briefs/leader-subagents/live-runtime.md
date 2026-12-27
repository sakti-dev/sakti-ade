# Leader and Worker runtime integration

Baseline `3bdcfc88`. Use [MAP.md](../../MAP.md) for the open parity
checklist and [the worker guide](../README.md) for build ownership.

| Lane | Rust and Blood surfaces | Acceptance |
| --- | --- | --- |
| Worker checkpoint | Rust `apps/host/src/workers/codemode/checkpoint.rs`; Blood `apps/host-blood/src/workers/{run,coordination,worktree}.blood` | Save the current attempt's authorized tree without touching the registered checkout. Repeat the same completion without writing a second checkpoint. Reject stale generation, changed checkout identity, and unsafe Git entries. |
| Leader live tools and takeover | Rust `apps/host/src/missions/specify/bindings.rs`; Blood `apps/host-blood/src/missions/specify/leader_tools.blood` | Deliver one queued message to the live Worker, run one slice control action, and finish an authorized takeover against its frozen worktree. |
| Background child scheduling | Rust `apps/host/src/toolkits/subagents/continuity.rs`; Blood `apps/host-blood/src/toolkits/subagents/{journal,dispatch}.blood` and `apps/host-blood/src/transport/plan_subagent_authority.blood` | Return the running receipt before Explore finishes, claim once, fence cancellation by assignment and attempt, and recover after process exit. |
| Provider-witness recovery and Explore web | Rust `apps/host/src/toolkits/subagents/recovery.rs` and `apps/host/src/toolkits/codemode/roles.rs`; Blood journal and `apps/host-blood/src/transport/plan_child_tools.blood` | Resume only after the saved provider witness and current pins are verified. Route bounded reads through the Explore scope and retain spill artifacts. |

The Worker uses a detached worktree at its saved base. The ordinary
finish path captures a diff from that base. A checkpoint must preserve
this delivery contract and give takeover an immutable tree with current
attempt authority. Reuse the Host's temporary-index and guarded Git
plumbing. Keep dispatch registration with integration until the real
checkpoint can be used by both completion and takeover.

The generated `checkpoint_mode_allowed` body in
`.scratch/blood-rewrite/leader-live-runtime/checkpoint-mode-port/port.blood`
matched the Rust predicate on 32 samples with zero blocked bodies.
The public `checkpoint_raw_mode_allowed` in
`apps/host-blood/src/workers/checkpoint.blood` adapts the body to the
six-character raw Git mode fields. Its focused test exercises all three
allowed modes as well as symlink, Git link, directory and malformed modes.
Use it for both the old and new fields when parsing a raw diff.
