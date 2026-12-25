# Build and Work Slice Iroh projection

Read the [wave and shared guidance](README.md). Own
`apps/host-blood/src/transport/build_wire.blood` and its colocated tests.
The integration owner registers outer dispatch and subscriptions.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/transport/build_wire.blood:26` | Keep `build_read_wire` as the tested GET projection. Reuse `build_mission_id` and `build_wire_error` for POST. |
| `apps/host-blood/src/transport/__test__/build_wire_tests.blood:27` | Run the existing read tests first, then extend the fake `Builds` layer for approval and add a fake `Slices` for result reads. |
| `apps/host-blood/src/missions/build/contract.blood` | Use `Builds.approve` for new authorization, exact replay, and gate errors. |
| `apps/host-blood/src/missions/work_slices/contract.blood` | Use `Slices.view` for state, diff, activity, and cursor. |
| `apps/host/src/missions/build/http.rs:22` and `apps/host/src/missions/work_slices/mod.rs:58` | Reference routes for Build and Work Slice reads. |

The starter GET projection is in its target module and verifies the
saved Build response and route errors. The translated Protocol Build
module provides wire types. The Blood request remains scoped to the
current wave.

1. Run `blood test src/transport/__test__/build_wire_tests.blood` in
   the pinned shell from `apps/host-blood`. Add a POST seam using
   `Builds.approve` with the shared request fields. Assert 202 for a fresh
   Build, 200 for exact replay, and 409 for a stale revision.
2. Add `GET /v1/missions/{id}/work-slices`. Resolve its Build before
   calling `Slices.view`. Verify the saved state, relative paths, and
   cursor. Exercise unknown Build, unavailable store, and a Build that
   exists before its slice is materialized.
3. Hand off request/reply examples and the subscription lookup needed
   by outer dispatch. Keep absolute filesystem paths out of replies.
