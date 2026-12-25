# Iroh Mission and Onboarding projections

Read the [wave boundaries](README.md#handoff-boundaries) and
[Onboarding wire guide](../../ONBOARDING-WIRE.md). Own
`apps/host-blood/src/transport/onboarding_wire.blood` and focused
projection tests. Propose outer dispatch and subscription changes to the
integration owner, who owns `iroh.blood` and the combined parity harness.

1. Drive a Mission read with a fake store through request decoding and
   response encoding. Assert Onboarding workflow and phase, plus the
   existing unknown-Mission result.
2. Project session state, the current reviewed diff, and activity
   history using the reference shapes. Capture the actual page cursor
   and exercise a handoff from that cursor to `onboarding/<mission_id>`
   live replay without duplicates. Return public fields and relative Git
   paths only.
3. Route Prepare, Start, Message, Confirm, and Complete through the
   coordinator. A review comes from the managed draft and Code Mode.
   Assert stale attempt and proposal errors and reject completion without
   saved approval. Keep completion retry behavior visible to the client.
4. Hand off sample Iroh envelopes that cover the combined acceptance
   path. Call out any remaining reference actions or response fields in
   the handoff so the integration owner can update the wire guide.

Refer to the [Rust protocol contract](../../../architecture/protocol.md#project-onboarding)
for field names and status codes. Follow its activity cursor contract when
the fixture envelope differs.
