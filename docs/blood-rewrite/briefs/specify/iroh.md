# Specify Iroh routes

Read the [wave boundaries](README.md#integration-boundaries),
[Specify service](../../../../apps/host-blood/src/missions/specify/contract.blood),
and [Rust Leader contract](../../../architecture/protocol.md#mission-leader-messages).
Own `apps/host-blood/src/transport/specify_wire.blood` and tests for that
module. The integration owner registers outer routes and subscriptions.

1. Use a fake `Specify` service to exercise request decode and reply
   encoding for `POST /v1/missions/{id}/turns`. Assert 202 for a new turn,
   200 for the same request, and conflict for a changed request.
2. Project `GET /v1/missions/{id}/conversation`, the Specify review,
   and a page from `/v1/chat-stream/specify/{id}`. Keep cursor semantics
   consistent with the existing activity envelopes and include no private
   worktree path.
3. Wire an explicit review confirmation carrying the revision. Exercise
   stale and repeat calls with the fake service. Check the Rust Specify
   [router](../../../../apps/host/src/missions/specify/http.rs) for the
   reference action shape, and document any narrower behavior for this
   slice. Hand off examples for the separate-client parity harness.
