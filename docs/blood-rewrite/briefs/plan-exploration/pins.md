# Project identity and Git pins

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/plan/exploration_contract.blood` | Implement `ExplorationPins.Git` and return a private EvidencePin. |
| `apps/host-blood/src/plan/exploration_pins.blood` | Keep the in-place adapted `valid_commit_id` helper. |
| `.scratch/blood-rewrite/plan-exploration/typed/{port.blood,translation.json}` | Generated full-ID predicate. The starter replaces emitted byte casts with ASCII scalar checks. |
| `apps/host/src/plan/explore.rs::inventory` and `apps/host/src/projects/git.rs` | Resolve a registered checkout, check root/common identity, pin current HEAD. |
| `apps/host-blood/src/projects/` and `projects/onboarding/review.blood` | Existing registry, resolver, preflight, and Git command policy. |

Own `plan/exploration_pins.blood` and
`plan/__test__/exploration_pins_tests.blood`. Resolve the requested
Project from the durable registry and compare canonical root and
common-dir with the saved identity before returning the full commit.
No dirty-file content, Git mutations, fetches, or credential access.
Support linked worktrees with their registered identity. Treat a missing,
replaced, or unborn checkout as ProjectUnavailable and preserve store
failures separately. Return root and common directory privately for the
evidence layer. Do not write pins to SQLite here. The parent loops over
the admitted scope in canonical order and uses the storage lane to
commit each pin. First check unchanged identity and tracked HEAD, then
advance the branch and demonstrate the old returned pin stays unchanged.

Handoff: report focused checks and results, which generated behavior you
kept, what took the most iteration, and what example would have helped.
If there was no translated body, report the first runnable check that
unblocked the lane.
