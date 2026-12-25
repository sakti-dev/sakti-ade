# Managed Onboarding worktree

Read the [wave boundaries](README.md#handoff-boundaries) and the
[review contract](../../ONBOARDING-INTERFACES.md#review-and-confirmation).
Own `apps/host-blood/src/projects/onboarding/worktree.blood`,
`review.blood`, and their module tests.

1. Use a disposable repo to create a detached draft inside a Host-owned
   directory and reopen it from its saved identity. Check that a repeated
   provision keeps draft edits and leaves the Project checkout unchanged.
2. Resolve the draft from trusted Host data and verify its common
   directory, base, and Project identity on reopen. Exercise a missing or
   mismatched draft. Surface an explicit failure if it cannot be recovered
   safely.
3. Capture a bounded diff from that draft and apply only the saved,
   approved review. Use the Rust Git checks as the reference for setup
   files, dirty or moved checkouts, Git operations in progress, and
   unsupported filters or encodings. Test a conflict and verify both the
   existing user change and the draft survive.
4. Exercise an interruption after Git writes. Reopen both worktrees and
   prove that repeating the same review returns its existing commit.
   Report any recovery cases that still gate production activation.

Use [Rust's Onboarding Git adapter](../../../../apps/host/src/projects/onboarding/git.rs)
and [Blood's existing review implementation](../../../../apps/host-blood/src/projects/onboarding/review.blood).
Hand off the trusted inputs needed for provisioning and the recovery result
the storage lane can use.
