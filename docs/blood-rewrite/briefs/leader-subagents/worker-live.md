# Live Worker coordination

Baseline `bda405ea`. Follow AGENTS.md and the
[worker guide](../README.md). The new
`apps/host-blood/src/transport/worker_coordination_runtime.blood` maps the
existing claim to `CoordinationRun` and names the three production tools.

Compose `WorkerCoordinationTools` with `Checkpoint.Host` for the live
Worker. Compare the callable tools and permission conditions with
`apps/host/src/workers/codemode.rs`. Keep one scope fence across the
runtime, catalog, and tool dispatcher. Once completion is recorded,
refuse later changes to the checkpointed tree and hand the exact frozen
snapshot to the normal integration path. A helper error after a
durable report, exact replay, and late cancel must preserve a
consistent terminal outcome. Use the existing Blood scheduler and
permission gates. Keep owner and generation from the Host claim.

The parent owns the disposable Iroh flow. Acceptance must include a
real checkpoint from the Worker tool, identical-report replay with
the same witness, and rejection of a subsequent workspace mutation
from that turn. Also cover a stale generation and the Restricted
Worker policy.
