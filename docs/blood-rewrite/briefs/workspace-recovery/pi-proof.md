# Pi pre-offer witness validation

Follow [the Blood worker guide](../README.md) and `AGENTS.md`. Own
`apps/host-blood/src/harnesses/providers/pi/witness.blood` and adjacent tests.
The parent owns subagent provider execution, journal and public E2E.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/harnesses/providers/pi/witness.blood` | Keep the generated-and-adapted `pi_witness_runtime`, witness shape, and equality guard. |
| `.scratch/blood-rewrite/workspace-recovery/typed-witness/port.blood` | Raw `ba.py translate --rustc` body. It emitted one function, zero TODOs and zero diagnostics. The in-place version flattens redundant blocks. |
| `apps/host/src/harnesses/providers/pi/session.rs` | Use `PiPreOffer::validate_role`, `witness_runtime`, `configured`, and `profile_id`. |
| `apps/host-blood/src/toolkits/subagents/witness_recovery.blood` | Existing generic proof service. Another worker owns its journal. |
| `apps/host-blood/src/agents/profiles.blood` | Reuse trusted selection/config resolution where available. |

Build the typed Pi identity validation seam. Input comes from saved
private storage and the pinned selection. Current runtime and profile
must come from a trusted resolver that only inspects local configuration.
Check the supported role, exact model selection, role-separated executable
stamp and salted profile. Reject malformed or mismatched proof and
preserve consistent runtime/auth error mapping. Include a fake resolver
with deterministic identity and a focused test for a changed executable,
changed profile, unsupported role and wrong selected model. Keep private
identity and credential values out of output. If the Blood Host lacks
the private native Pi launcher boundary needed for production, make
that absence explicit for integration and fail closed. Do not infer
pre-offer status from generic ACP timeouts.

Translation source is the exact `witness_runtime` function from
`aad4c269`. The typed generator ran under the pinned Nix shell with its
Forge-based driver. No runtime differential cases ran. Provider identity
and configuration loading need a manual port.
Report starter reuse, focused checks and what remains for live integration.
