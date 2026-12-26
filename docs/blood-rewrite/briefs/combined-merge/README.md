# Combined Verify and Merge

Port the single-Project candidate path from
`apps/host/src/missions/merge/git.rs` and `apps/host/src/missions/verify/`.
Build a deterministic two-parent commit with Git's indexless three-way merge
when the target diverges. Ask the reviewer to inspect the diff from the target
pin and run approved checks against the same candidate. A conflict blocks
Verify. A moved pin expires the approval. Retry starts a fresh Verify and
its passing result requires a new Merge approval.

The Rust operations are private to the Host binary and the Git/SQLite
pipeline has no standalone translation target. Reuse Blood's Git runner
and verify the candidate, stale approval, conflict, and restart through Iroh.
