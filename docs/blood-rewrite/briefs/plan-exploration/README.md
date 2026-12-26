# Global Plan & Exploration

A scoped Plan turn creates one durable Exploration. Each Project is pinned
to its registered checkout and immutable commit. Agent evidence reads that
commit. The Iroh lookup exposes the saved scope, partial findings and
terminal outcome across restart. A cancellation ends the active turn and
its Exploration without discarding committed output.

Read [shared worker guidance](../README.md) and [AGENTS.md](../../../../AGENTS.md).
Coordinate focused compilation and tests in the shared checkout. Use Forge
for Rust in the pinned Nix shell, with at most two build and two test jobs.
Edit assigned paths only. The parent wires the runner and Iroh dispatch,
adds the cancellation schema to Reylo, and runs E2E. Keep the Client out
of this wave.

| Lane | Brief |
| --- | --- |
| Durable Exploration and pin storage | [Storage](storage.md) |
| Git identity and Project pins | [Pins](pins.md) |
| Read-only evidence and tools | [Evidence](evidence.md) |
| Plan cancellation and recovery | [Cancellation](cancellation.md) |

The shared contract is `apps/host-blood/src/plan/exploration_contract.blood`.
Reuse the current Plan `Store`, `Turn`, and `ProjectScope`. Use UUIDs and
canonical Project ordinals. The storage lane owns `plan/sqlite.blood`;
cancellation owns its transaction in a separate file. Public handlers
and runner integration bind after the lane functions pass focused checks.

## Typed translation

Source base `f2431455`. From the pinned Nix shell the parent ran the
Forge-backed command
`ba.py translate .scratch/blood-rewrite/plan-exploration/rules.rs .scratch/blood-rewrite/plan-exploration/typed --rustc`.
It produced two bodies and zero blocked functions or diagnostics. The
generated package passed `blood check`. There were no differential runtime
samples. Inspect `typed/{port.blood,translation.json}` for the indexed form
of Rust `explore.rs::fair_shares` and the full lowercase commit ID rule.
The target modules contain the adapted bodies. SQL transactions, Git
process handling, and ACP/cancellation wiring have no standalone typed
target here.

## Parent acceptance

Start disposable Git repositories and fake ACP with real Iroh and
Psychoscript. Submit a scoped Plan turn, pin both heads and advance one
branch during the run. Verify the provider sees older tracked text,
never checkout edits or out-of-scope files. Kill or restart the Host and
read the same Exploration ID and commits. Cancel another active turn
after a committed delta, check replay and retained findings, and assert
its provider closes. Reuse the agent-selection and Mission lifecycle
scenarios as regressions.
