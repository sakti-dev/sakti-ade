# Canonical Mission proposal approval

Read `AGENTS.md` and shared briefs guidance. Own the canonical approval
domain adapter and route. Parent owns Iroh dispatch and headless acceptance.
Leader retry and Explore attachment have separate workers. Coordinate any
shared approval helper explicitly before editing.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/approval/canonical_approval.blood` | Start with the canonical approval request. |
| `apps/host/src/missions/approval/{http,mod,store}.rs` | Match `approve`, result projection, durable replay, effective selection and Git pins. |
| `apps/host-blood/src/missions/approval/approval.blood` | Reuse narrow approval validation and stored proposal data when semantics match. |
| `apps/host-blood/src/transport/mission_approval_wire.blood` | Preserve the existing `/approve` contract and put canonical dispatch in its own handler. |

Canonical `POST /v1/mission-proposals/{id}/approval` receives `revision`,
`leader_selection` and optional `permission_mode`. Create or replay the
same Mission for the same reviewed input. Preserve all proposal evidence,
revalidate pins and selection, and retain durable Leader attempt provenance.
Coordinate the queue contract with the Leader retry worker. Add focused
tests for replay, stale pin, stale revision and permission selection. This
is stateful integration without a suitable typed translation. Coordinate builds.
