# Mission Explore Report attachment

Read `AGENTS.md` and shared briefs guidance. Own attachment persistence and
a dedicated wire handler. Parent owns Iroh dispatch and headless acceptance.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/approval/explore_reports.blood` | Start from the pinned lookup, attachment result and report limit. |
| `apps/host/src/missions/approval/http.rs` | Match `attach_explore_report`, validation, replay and wire status. |
| `apps/host/src/missions/explore_reports.rs` | Match `completed_attempt` and its full Project and report evidence requirements. |
| `apps/host-blood/src/missions/approval/approval.blood` | Reuse existing Explore Report evidence validation where compatible. |

Example `{"method":"POST","path":"/v1/missions/<id>/explore-reports","body":{"worker_id":"<uuid>"}}`.
Persist the pin and check the cap in one transaction. An exact replay returns
the existing pin even if the latest attempt later changes. Cover unknown
Mission, invalid ID, wrong Project, incomplete report, replay and capacity.
Match how the Rust Mission detail uses the attachment, and carry it through
where supported. This is SQLite orchestration without a typed translator
target. Coordinate shared builds with the parent.
