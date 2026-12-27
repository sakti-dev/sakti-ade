# Vibe readiness and Iroh contract

Own focused Vibe tests under `apps/host-blood/src/agents/__test__/` and
`docs/blood-rewrite/ONBOARDING-WIRE.md`. Coordinate provider changes and
transport routing with the integration owner.

[Shared Onboarding interfaces](../../ONBOARDING-INTERFACES.md)

## Work and acceptance

1. Exercise the existing Vibe adapter against fake ACP. Verify availability,
   fresh session start, ordered text deltas, and cleanup when the provider
   refuses a turn or returns malformed output. Capture the startup
   requirements for a private provider cwd and supported selection.
2. Prepare a separate, opt-in smoke check using an approved Vibe account
   and an inert local prompt. Run it only if execution with that account
   has been authorized. Report whether the check ran and what it verified.
   Keep credentials and private provider output out of fixtures and logs.
3. Describe the UI's Iroh sequence with concrete envelopes for Project
   Onboarding lookup and prepare, start, follow-up, subscription and
   reconnect, diff review, explicit confirmation, and conflicts. Mark
   routes pending until the combined run verifies them.
4. Keep the examples on the existing request and activity envelopes.
   Distinguish review display, permission to run an agent tool, and
   confirmation to apply reviewed Git changes. Each has its own event or
   action.

References: [Blood Vibe adapter](../../../../apps/host-blood/src/harnesses/providers/vibe/acp.blood) ·
[Rust Vibe harness](../../../../apps/host/src/harnesses/providers/vibe/) ·
[Project-to-Plan wire examples](../../PROJECT-PLAN-WIRE.md) ·
[Rust Onboarding contract](../../../architecture/protocol.md#project-onboarding)
