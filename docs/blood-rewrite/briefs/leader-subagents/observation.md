# Captain inventory and Worker observation

Own `apps/host-blood/src/toolkits/worker_observation/` and a new
`apps/host-blood/src/plan/mission_observation.blood`. Keep the in-place
`parse_operation` and `valid_id` starter in `selector.blood`.
Compare `apps/host/src/toolkits/worker_observation/{mod,scope,build,explore,cursor}.rs`
and `captain_missions_sqlx` in `apps/host/src/plan/codemode.rs`.

Implement a read-only tool dispatcher for `mission.list`, `mission.get`,
`worker.list`, `worker.status` and `worker.read`. Accept the DB path, the
Host-supplied parent scope and turn, the optional Mission, the pinned
Project IDs, and the tool call. Read through one transaction. Recheck
authorization on every page, including that a Captain's visible Mission
has all members in the grant and a Leader's linked Explore result keeps
the originally pinned attempt. Compare against existing
`apps/host-blood/src/missions/approval/{inventory,explore_reports}.blood`.
Do not accept authority from tool arguments. Keep cursors stable across
authorized turns and preserve the Rust result and response size limits.

Add focused tests with migrated, disposable rows for foreign Projects,
scope denial, pagination, invalid selectors and changed cursor source.
Parent owns tool catalog and runtime wiring. Report the dispatcher signature,
remaining gaps and the smallest check. Follow AGENTS.md and leave shared
checkout builds and E2E to the parent.
