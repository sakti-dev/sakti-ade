# Agent Configuration & Selection

This wave makes provider settings usable from the standalone Blood Host.
Discovery reports what this Host can execute. The database retains profiles,
model settings, manual selections, runtime enablement and role preferences.
A new turn or Build resolves its selection at admission and keeps the
resulting configuration with the queued work.

Read [shared worker guidance](../README.md) and [AGENTS.md](../../../../AGENTS.md).
Run the smallest Blood check that answers the immediate question. Coordinate
compilation and tests with the parent in this shared checkout. Any Rust
verification must use Forge in the pinned Nix shell with at most two build
and two test jobs. Each lane owns its listed module and colocated tests.
The parent owns the shared contract, Iroh dispatch hook, runtime consumers,
any shared migration, and end-to-end verification.

| Lane | Brief |
| --- | --- |
| Discovery and capabilities | [Catalog](catalog.md) |
| Profile and model settings | [Profiles](profiles.md) |
| Preferences and precedence | [Selection](selection.md) |
| Public catalog and settings wire | [Iroh](iroh.md) |

The shared contract is `apps/host-blood/src/agents/configuration_contract.blood`.
Reuse `Configuration` and `Selection` in `agents/adapter.blood`. A profile ID
records provenance. Runtime dispatch uses the resolved configuration,
and existing work can replay after preferences change. Existing rows
without a new binding keep their managed configuration on recovery.
For this wave two profiles can share managed Vibe and select different
models. Catalog discovery must not mark a provider runnable simply because
Rust supports it.

## Typed translation

From source base `0dd06020`, the integration owner ran the Forge-backed
`ba.py translate .scratch/blood-rewrite/agent-configuration/rules.rs .scratch/blood-rewrite/agent-configuration/typed --rustc`.
The small crate projects the Rust agent ID grammar, custom-model provider
set, and the role-before-global precedence. Inspect
`.scratch/blood-rewrite/agent-configuration/typed/port.blood` and
`translation.json`. The driver emitted three bodies, blocked zero and
reported zero diagnostics. CFG setup, SQLite transactions and wire
decoding have no standalone typed target here. No differential runtime
samples were run. Starter adaptations are in the target modules listed
in each brief.

## Parent acceptance

Run separate Iroh processes against a fresh migrated SQLite database and
fake ACP. Create two profiles with distinct models. Submit a Plan turn
against the first profile, update the role preference, restart, and verify
that a replay uses its original snapshot and a new turn uses the updated
choice. Exercise Specify, Worker and Verify through Merge to Done with
disposable Git repositories. Check one mismatched profile request and
one stale revision. Keep the existing lifecycle path as a regression.
