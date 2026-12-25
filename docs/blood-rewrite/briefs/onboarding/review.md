# Checkout review and approval

Port the Git preflight and the explicit review seam under
`apps/host-blood/src/projects/onboarding/review.blood` and
`apps/host-blood/src/projects/onboarding/__test__/review_tests.blood`.
Use the review interface published by the integration owner. Test with
throwaway repos and local fixture commits.

[Shared Onboarding interfaces](../../ONBOARDING-INTERFACES.md)

## Work and acceptance

1. Capture checkout identity and the changed paths needed by preflight.
   Cover staged, unstaged, and untracked files. A read request must leave
   HEAD, the index, and the working tree untouched.
2. Produce a review tied to Project, attempt, checkout, and exact diff.
   Verify a changed draft or stale proposal returns a conflict before any
   mutation. A snapshot token alone grants no permission.
3. Exercise explicit confirmation and completion as separate actions.
   Repeat completion for the same review and verify it is idempotent.
   Cover overlapping changes, rewritten target, and unrelated staged or
   unstaged edits. Preserve the draft on conflict and surface blocking
   paths where the Rust contract supplies them.
4. Report the exact review data the session worker must persist and the
   mutation results the transport must expose. Batch local Git fixture setup
   and reuse the Project checkout resolver where applicable.

References: [Rust Onboarding Git](../../../../apps/host/src/projects/onboarding/git.rs) ·
[Mission diff implementation](../../../../apps/host/src/missions/diffs/) ·
[Onboarding review contract](../../../architecture/protocol.md#project-onboarding)
