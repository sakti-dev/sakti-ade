# Worker Permissions & Provider Runtime

Base: `30881086`. Read [shared worker guidance](../README.md) and AGENTS.md.
The coordinator owns transport and shared checks. Use Forge for all Rust
compilation/tests with at most two build and two test jobs. Use isolated
Blood scratch checks while other workers edit the shared checkout.

| Lane | Brief |
| --- | --- |
| Policy and narrow Rust/Blood comparison | [Policy](policy.md) |
| Durable decisions and generation fencing | [Store](store.md) |
| Code Mode and capability enforcement | [Runtime](runtime.md) |
| Acceptance and regression coverage | [E2E](e2e.md) |

The Rust managed Vibe inventory only advertises Full Access. The current
Blood Vibe process likewise has direct workspace access and an ACP reply
adapter alone cannot enforce restricted modes. Keep its restricted
dispatch fail-closed. A restricted adapter must independently enforce
that provider writes can only enter via Host tools. Prove the gated
dispatch with an in-process scripted adapter, or with a genuinely
confined provider lane if a suitable existing boundary can be reused.
Never add a flag that merely declares an unrestricted provider safe.

Permission consent covers one exact action in one live generation.
Restart expires unresolved consent. Reopen the same draft through Resume,
then request fresh approval from the new generation. Keep the prior
record visible as expired. Never execute a recorded write automatically
after restart. Release/Iroh tests must not invoke accounts or credentials.

## Typed translation

`ba.py translate .scratch/blood-rewrite/worker-permissions/policy.rs
.scratch/blood-rewrite/worker-permissions/typed --rustc` produced 2 of 2
bodies and zero diagnostics. The input takes the Rust bodies of
`mutation` and `needs_approval` verbatim from
`apps/host/src/toolkits/codemode/approvals.rs` and supplies the matching
standalone enum. The report and generated code are under `typed/`.
Adapted code is already in
`apps/host-blood/src/workers/permission_policy.blood`. The adapter uses
the existing shared enum, drops redundant string copies, and expresses
the same two-name match as equivalent comparisons. Runtime parity is a
separate test. SQLite, provider isolation and Iroh have no useful
standalone Rust translation root for this wave.

The prepared package passed `nix develop -c bash -euc 'cd apps/host-blood && blood check'`.
The coordinator will connect Iroh after the ledger functions bind.
