# Mission and Worker workspace views

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/toolkits/workspace/views_contract.blood` | Implement `MissionWorkspace.Sqlite(path: str, data_dir: str)`, consuming `WorkspaceRead` and `RegisteredWorkspace` as needed. |
| `apps/host-blood/src/missions/workspace_views.blood` | Starter distinguishes live worktrees from commit-only views. |
| `apps/host/src/missions/diffs/{mission,onboarding,store,wire}.rs` | Membership, partial readiness, and projection semantics. |
| `apps/host-blood/src/missions/work_slices/multi_scheduler.blood` | Join the current mission gate to blood_multi_builds, pins, current slices and integration receipts. |
| `apps/host-blood/src/workers/worktree.blood`, `src/projects/onboarding/` | Host-controlled attempt and draft worktree roots. |

Own `apps/host-blood/src/missions/workspace_views.blood` and
`missions/__test__/mission_workspace_tests.blood`. Build views use
persisted base_commit and tip_commit with the Project's proven checkout
identity. Worker views are only current unintegrated attempts; validate
the host-controlled path, canonical Git common identity and saved base.
Keep other Project views readable if one checkout is absent. Preserve
the existing onboarding Git handler at integration unless the new
projection can prove the same saved managed draft. Use typed not-ready,
unknown and missing-Build errors. Do not create worktrees, move HEAD,
or use a Worker or registered checkout as a substitute for the Mission's
integrated view.

No useful typed standalone body for SQLite identity/authorization joins.
Start with a fixture that has one healthy pin and one missing Project
and use fake WorkspaceRead/RegisteredWorkspace layers. Then cover
integrated/superseded Worker exclusion and a wrong-Mission lookup.

Handoff: report focused checks, what generated behavior you kept, what
took the most iteration, and what example would have helped. If no
translated body was useful, report the first runnable check.
