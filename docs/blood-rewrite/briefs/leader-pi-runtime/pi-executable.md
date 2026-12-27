# Pi executable identity

Own `apps/host-blood/src/harnesses/providers/pi/executable_identity.blood` and adjacent tests. Follow AGENTS.md and the [worker guide](../README.md). Parent owns shared compilation and E2E.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/harnesses/providers/pi/executable_identity.blood` | Keep and type-check `pi_runtime_stamp_material`; replace its raw fingerprint argument representation with a typed tuple if needed. Implement `pi_resolve_executable_stamp(root: str) -> str` with `PiWitnessError`. |
| `apps/host/src/harnesses/providers/pi/mod.rs`, `apps/host/src/harnesses/roles.rs`, `apps/host/src/harnesses/catalog.rs`, and `apps/host/src/harnesses/launch.rs` | Follow `rpc_program`, `candidates`, `runtime`, `Observation::fingerprint` and the trusted PATH rules. |

Use precise ctime seconds and nanoseconds, dev and inode, and the canonical path tuple with the exact Rust byte layout. Keep probe behavior and availability distinctions. Avoid launching Pi in validation. Test changed executable, explicit invalid override, and wrong observation fingerprint. Filesystem and serde boundaries are manual. No deployment setup, real accounts or Rust changes. Report what you reused and what remains unverified.
