# Subagent journal and restart

Own `apps/host-blood/src/toolkits/subagents/journal.blood` and adjacent
journal tests. Keep the `CURRENT_ATTEMPT_SQL` starter. Use Rust
`apps/host/src/toolkits/subagents/{continuity,recovery}.rs` and the existing
`subagent_runs`, `subagent_assignments` and `subagent_attempts` tables.
Use the existing shared WAL open policy.

Expose admission, execution claim, terminal settlement and recovery
APIs. Parent identity and pinned projects come from the Host. Retain
the Rust deduplication key and current-attempt compare-and-set.
Record the distinction between pre-dispatch retry and ambiguity after
dispatch. Add a rollback test and a migrated legacy row fixture.
Coordinate argument and return types with the dispatch lane in the
shared brief. Parent owns startup wiring. Follow AGENTS.md and leave
shared builds and E2E to the parent.
