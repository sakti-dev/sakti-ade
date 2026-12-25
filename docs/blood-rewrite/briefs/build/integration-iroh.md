# Register Build routes and worker journal in Iroh

Read the [Build wave](README.md) and [worker guidance](../README.md).
Own `apps/host-blood/src/transport/iroh.blood`, the Build-specific
transport runtime wiring and focused transport tests. Keep runner and
migration changes with the integration owner and migration worker.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/transport/build_wire.blood:67` | Keep the tested GET and POST Build seams plus the Work Slice projection at line 163. POST receives the complete Iroh envelope. |
| `apps/host-blood/src/transport/__test__/build_wire_tests.blood` | Reuse existing projection tests and add checks around dispatch and polling. |
| `apps/host-blood/src/transport/specify_runtime.blood` | Follow the opt-in configuration and SQLite wiring pattern. |
| `apps/host-blood/src/missions/work_slices/slices.blood:496` | Use `Slices.view(build_id, after_seq, 1)` for durable cursor and next-event reads. |
| `apps/host-blood/src/missions/build/admission.blood` | Wire `Builds.Live`, `Store.Sqlite`, and a `Bases` adapter using the registered Project checkout. |

The Build wire module is the checked starter. Protocol translation
contributed types only. Use the existing Blood projections and fake
services for integration tests.

1. Register `GET/POST /v1/missions/{id}/build` and
   `GET /v1/missions/{id}/work-slices` before the generic Mission match.
   Gate Build with `SAKTI_BLOOD_BUILD=1` and use
   `SAKTI_BLOOD_PLAN_DB` for the migrated DB, following Specify.
   Keep the existing FFI exports.
2. Register worker subscriptions with **`id = build_id`** and
   **`turn_id = attempt_id`**. This matches the landed journal and the
   head cursor from Work Slice read. Test the next event, idle at head,
   rejection of an unknown Build, and resync for a future cursor or a
   gap. Compare the cursor against the head before converting it to
   a signed SQLite value.
3. Check approval retry, normal Work Slice read, and that a Build with
   a pending materialization still returns `200` and `slice: null`.
   Hand off the runtime config and focused commands. Use the pinned Nix
   shell, Forge for Rust, and the shared verification limits.

The integration owner wires the tick runner separately. Build approval
must persist and return without running the Worker on the request path.
