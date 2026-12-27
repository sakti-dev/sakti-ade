# Pi profile identity

Own `apps/host-blood/src/harnesses/providers/pi/profile_identity.blood` and adjacent tests. Follow AGENTS.md and the [worker guide](../README.md). Parent owns shared compilation and E2E.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/harnesses/providers/pi/profile_identity.blood` | Keep `pi_split_model` and add `pi_resolve_profile_identity(model: Option<str>, salt: str) -> str`. Use the existing `PiWitnessError`. |
| `.scratch/blood-rewrite/leader-pi-runtime/typed-model/port.blood` | Parent ran `ba.py translate --rustc` on exact Rust `model`; 1 emitted, zero blocked or diagnostics, no runtime comparisons. The in-place version folds duplicate generated checks. |
| `apps/host/src/harnesses/providers/pi/config.rs` and `session.rs` | Port only private configured and ambient identity, including the selected model normalization, byte ordering and exact SHA-256 domain. Do not change Rust. |

Read models.json safely with the same bounds, ownership and mode checks, no link following at open, and no configured shell execution. Match missing file, unsupported settings and missing credentials in the Rust reference. Use only synthetic credentials and fixture providers in tests. Return a salted identity, with no private credential content in output. The parent will compose the executable resolver. Report what you reused and what remains unverified.
