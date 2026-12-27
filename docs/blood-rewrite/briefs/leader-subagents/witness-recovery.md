# Subagent provider witness recovery

Baseline `bda405ea`. Follow AGENTS.md and [the worker guide](../README.md).
Own `apps/host-blood/src/toolkits/subagents/witness_recovery.blood` and
adjacent tests. Use its in-place `WITNESS_CANDIDATE_SQL` query. Compare
`apps/host/src/toolkits/subagents/{recovery,continuity}.rs` with the
Blood journal's claim and settlement behavior. The parent owns Host
route and authority integration.

Port durable candidate observation and replacement-attempt CAS. A
provider service must prove the saved pre-offer witness, current
assignment, and selection before replacement. Recheck that the old
attempt produced no tool or reply effects and its witness is unchanged
inside the writer transaction. Preserve the child ID and original
attempt lineage, and never automatically retry an ambiguous dispatch.
Use a fake proof service in disposable fixtures. Track any live
provider continuation ABI absent from Blood as an explicit gap.
SQL and provider seams are hand-written. Parent owns shared build and
headless E2E. Report starter usefulness and gaps.
