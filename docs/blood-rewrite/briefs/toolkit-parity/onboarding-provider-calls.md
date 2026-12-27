# Onboarding Code Mode provider calls

| Artifact | Interface and ownership |
| --- | --- |
| `apps/host-blood/src/projects/onboarding/session.blood` | Keep the setup-turn state machine. Introduce a bound start path and a nonterminal provider-call update for the normal Host entry point. Direct callers without a grant must retain the current fail-closed behavior. |
| `apps/host-blood/src/transport/onboarding_wire.blood` | In `onboarding_tick`, issue a turn binding only when the helper and managed scope are available. Hold one call ledger through the turn and return each frame through `AcpReply`. Keep the legacy Code Mode branch for existing callers. |
| `apps/host-blood/src/missions/specify/run.blood` | Reuse the active turn's bound request/reply pattern and remaining turn budget. |
| `apps/host-blood/src/transport/role_web_fetch_runtime.blood` | Bind `.Onboarding` for the scoped script and overflow artifacts once the role owns a reply path. |

Use Rust's Project Onboarding tool grant as the reference. Start with the
already-callable review and skill actions, then add the bounded web fetch
tool when its helper is configured. A provider call must identify the live
session and binding. Close the run when its attempt is no longer current.
Use fake ACP to exercise discovery, tool reply, overflow ownership, stale
binding refusal and restart. Preserve the original private managed draft
and its review gate. The transport work is integration wiring, so a
typed translation of a pure Rust function does not cover this boundary.
