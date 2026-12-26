# Restricted Worker Runtime

Base `2183801d`. Read [shared worker guidance](../README.md) and AGENTS.md.
The coordinator owns Worker runtime wiring, Iroh routes, and all E2E.
Keep shared entry points buildable during edits. Run focused tests in
isolated scratch, use pinned Nix and Forge for Rust with at most two build
and test jobs. Keep prompts short. Report reuse, exact checks and friction.

| Lane | Brief |
| --- | --- |
| Process isolation | [Confinement](confinement.md) |
| Capability and selection | [Dispatch](dispatch.md) |
| Exact permission continuation | [Continuation](continuation.md) |
| Safe permission history | [Readback](readback.md) |

The scope is a confined local fake ACP provider and Host-mediated tools.
Existing unrestricted Vibe remains Full Access only. Never treat an
environment flag, successful ACP handshake, or an executable pathname as
proof of provider confinement. The coordinator will wire the confined
fixture in an isolated test build if it cannot be selected safely in the
normal Host. Keep repository and credentials outside the child sandbox.

## Typed translation

The input at `.scratch/blood-rewrite/restricted-worker/capability.rs`
projects the mode-independent conjunction in
`apps/host/src/workers/execution/capabilities.rs::normalize`. Provider
identity, availability and dispatch selection are outside this projection.
The coordinator ran `ba.py translate <input> <wave scratch>/typed --rustc`
using the Forge-backed driver. One body generated, zero blocked, zero
diagnostics. See `typed/translation.json` and `typed/port.blood`. The
adapted body is in `apps/host-blood/src/workers/restricted_capability.blood`
with a named struct for the three predicates. No runtime parity was run
during preparation. Process isolation, continuation transactions and
readback SQL have no standalone typed Rust translation candidate here.

## Coordinator acceptance

The shared contract and translated starter passed `blood check`. A simple
`bwrap --unshare-all` probe launched the pinned Nix `true` executable
with a read-only runtime mount. This proves basic namespace availability.
The confinement lane must verify the actual provider launch boundary.

The coordinator will run a fresh two-Project Iroh scenario using the
confined fake ACP and real Psychoscript. The fake provider will submit a
guarded write, receive a pending result, and make a later exact call.
Assert no write while pending, one write after Allow, and no write after
Deny. Verify the result in the project trees after Merge. Restart with
one request pending and verify the old request expires and a resumed
generation requests permission again. Read Mission history and assert it
contains the old and new generations without action arguments. Keep the
existing Recovery path as a separate regression check.
