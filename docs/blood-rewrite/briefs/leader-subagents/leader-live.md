# Live Leader coordination and takeover

Baseline `bda405ea`. Follow AGENTS.md and [the worker guide](../README.md).
Own `apps/host-blood/src/missions/specify/live_leader_runtime.blood`,
its integration in `missions/specify/run.blood`, and narrowly related
Leader coordination files. The Worker lane owns Worker runtime files.

Use the in-place starter (`live_leader_tool_names` was later removed as unused in `4e7ea24a`). Compare live grants
and effects with `apps/host/src/missions/specify/bindings.rs`.
Wire `LeaderCoordinationTools` and scoped Worker observation only for
a current turn with authority over the same Mission and Build. Keep
recovery advisory turns read-only. Use existing Build/slice control and
checkpoint interfaces. For takeover completion, fence the frozen
attempt and generation, then hand its checkpoint to the existing
integration path exactly once. If a shared Worker interface is missing,
report the exact signature and leave that dependency to the parent.

Include focused tests for role refusal, stale turns, exact replay, and
dispatch through the live grant. Parent owns shared build and Iroh E2E.
The port is stateful routing, so the starter was written against the
existing Blood interfaces. Report starter usefulness and parity gaps.
