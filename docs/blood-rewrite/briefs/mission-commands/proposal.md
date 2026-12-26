# Proposal input and revision

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/transport/proposal_revision_wire.blood` | Implement the full-input proposal create and revision routes while retaining the current narrow create route. |
| `apps/host-blood/src/missions/approval/{approval,contract,inventory}.blood` | Existing operations and revisions, request replay, and dual-layout read contracts. |
| `apps/host/src/missions/approval/{http,checks,store}.rs` | Strict input, scoped Plan/Exploration evidence and immutable Project branch pins. |
| `crates/protocol/src/mission.rs` | CreateMissionProposal, ReviseMissionProposal and MissionProposal wire fields. |

Port create with the full structured input and PUT revision. Preserve
immutable evidence and reviewed Git pins on collection reads. Enforce
the currently open proposal and expected revision, exact replay,
request conflict, and rejected stale updates. Reuse the existing
proposal tables. If approval of the full shape calls for a shared
Mission detail change, tell the parent exactly what must change and
preserve the previous wire shape. SQL and Git orchestration dominate
this lane, so use a disposable completed Plan and Git fixture as the
starter check.

First request is PUT `/v1/mission-proposals/{proposal_id}` with the
Rust revision DTO nested under the Iroh `body` field. Cover the
current proposal, exact replay, changed-payload replay, and a stale
revision against the same durable proposal.
