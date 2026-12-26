# Managed Skills API parity

Read `AGENTS.md` and shared briefs guidance. Own the managed skills API and
store adapters. Parent owns Iroh acceptance with an injected source.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/transport/skills_wire.blood` | Start from `skill_install_path`. Dispatch Rust-form install and enablement while preserving Blood publish and revision-aware enablement. |
| `apps/host/src/skills/{mod,store}.rs` | Match managed list, source installation, enable/disable, replay and status codes. |
| `crates/protocol/src/skills.rs` | Canonical public payload and managed projection. |
| `apps/host-blood/src/skills/{registry,install,install_contract}.blood` | Reuse installation safety checks, Fixture source and shared storage. |

Route `{"method":"POST","path":"/v1/skills/managed","body":{"source":"example/skills","slug":"demo"}}`
as source installation in addition to the existing alias. Run a canonical
`PUT` with `{"enabled":true}` through the same registry truth as workflow
enablement. Preserve compatibility for existing richer Blood requests and
avoid racy reads or double installation. Match the Rust managed projection
for installed skills and report any remaining projection differences.
The starter adapts route selection manually. Coordinate shared tests.
