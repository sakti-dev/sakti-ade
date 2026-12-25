# Separate-process Merge acceptance

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/tests/projects_parity.py::check_specify` | Extend the existing Build → Verify fixture after its recovery checks. Use its fake ACP and real worktree. |
| `apps/host-blood/src/missions/merge/contract.blood` | `POST /v1/missions/{id}/merge` takes `request_id` and current `review_id`. |
| `docs/blood-rewrite/briefs/merge/README.md` | Expected pin and replay semantics. |

Own only `apps/host-blood/tests/projects_parity.py`. Set
`SAKTI_BLOOD_MERGE=1` for Merge scenarios. Verify GET supplies `review_id`,
`target_branch`, and `target_commit` along with the existing commit. Merge
POST returns `202 {"request_id": ...}`, exact repeat returns 200 with the
same body, and changed payload under the same ID returns 409.
Merge GET returns the latest operation or null: `request_id`, `phase`
(`queued`, `done`, `stale`, or `blocked`), `merged_commit`, and
`error_code`. Wait for done, inspect Git HEAD and actual checkout contents,
restart, and replay. Include a target-moved case that preserves the new tip
and returns a stale receipt with `review_pin_changed`. To avoid affecting
earlier Verify assertions, for the moved case advance the disposable checkout
after Verify and before Merge, then use a new Verify fixture or clone the
before-move state using the SQLite backup API. Reuse helper functions where
it makes control flow easier to read. The integration owner runs parity.
