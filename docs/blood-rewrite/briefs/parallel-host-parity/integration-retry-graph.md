# Preserve the full Rust Build on Integration retry

Read `AGENTS.md` and the shared briefs guidance. Own the legacy adoption code
in `missions/integration/inventory.blood` and its legacy-focused Blood tests.
Parent owns public Iroh acceptance and other transport changes.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/integration/inventory.blood` | Start at `retry_legacy_check` and `retry_accept_legacy`. Keep wrapper-first decoding and replace the single-slice guard only once all persisted siblings are adopted. |
| `apps/host-blood/src/missions/integration/__test__/retry_legacy_tests.blood` | Extend this shared schema and disposable Git fixture with multiple slices and Projects. |
| `apps/host-blood/src/missions/delivery/` | Read scheduler states, dependencies, pin updates and publication checks. |
| `apps/host/reylo/schema.sql` | Read the Rust build, worker, `wi_current`, winner and effect records used by the fixture. |

The existing code writes only the selected slice to Blood while publishing a
graph for the whole Rust Build. Carry over all sibling slices, current attempt
IDs and durable outcomes with the original dependency order and per-Project
pins, including integrated siblings. Avoid repeating their Git effects. An
unsupported active sibling must leave the Rust-owned Build intact and return
the matching refusal rather than silently completing a smaller Build. Preserve
exact replay and test a second eligible retry on an adopted Build, with no
duplicate acceptance for the original attempt. Report remaining Rust states
that cannot be adopted. This is SQLite and Git state orchestration, so a typed
translation was not applicable. Coordinate the shared build slot with parent.
