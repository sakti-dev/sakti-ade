# Scoped Git evidence tools

- Rust reference `apps/host/src/toolkits/workspace/git.rs` and role-level
  bindings in `apps/host/src/toolkits/codemode/port.rs`.
- Blood owner module `apps/host-blood/src/toolkits/workspace/git_evidence.blood`
  and adjacent tests. Reuse existing Project Workspace and Plan evidence
  helpers where their existing boundaries match.

Port the Rust read-only Git tool operations that are callable through
the granted toolkit. Preserve mount identity, pinned commit behavior,
and output bounds. Do not add general Git command execution. First
check uses two commits and a dirty Worktree. Verify that a pinned turn
sees its reviewed commit and the Worktree grant sees the allowed
changed state. Cover disabled discovery and cross-Project refusal.
