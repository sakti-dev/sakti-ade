# Project and UI contract

Own `apps/host-blood/src/projects/selection.blood`, its focused tests,
and `docs/blood-rewrite/PROJECT-PLAN-WIRE.md`. Keep the existing Project
registry interface. The integration owner owns the actual Iroh dispatch
and Plan transport projection.

## Reference

- [Shared interfaces](../../INTERFACES.md)
- [Existing Blood Project domain](../../../../apps/host-blood/src/projects/)
- [Rust Project registry contract](../../../architecture/protocol.md#local-project-registry)
- [Rust Plan contract](../../../architecture/protocol.md#global-plan)
- [Iroh commands](../../../../apps/host-blood/README.md)

## Deliverable and checks

1. Resolve normalized Project IDs against the registry for Plan
   acceptance. Return public Project identity in canonical scope order.
   Unknown IDs produce an explicit error. Keep private common directories
   and checkout paths out of the public Plan scope.
2. Document the request and response sequence a rewritten UI needs to
   list and select a Project, submit and retry a Plan turn, load the
   transcript, subscribe by cursor, and resync. Include concrete success
   and error examples using the existing JSON envelope. Identify Plan
   routes as pending until the combined implementation is verified.
3. Verify empty scope, ordering, and unknown IDs with a registry fixture.
   Reuse the existing parity harness when checking public registry
   fields. Add checkout detail only if the initial Project-to-Plan flow
   needs it.
