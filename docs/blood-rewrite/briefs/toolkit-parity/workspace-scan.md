# Scoped workspace read and scan

- Rust reference `apps/host/src/toolkits/workspace/{fs,scan,paths}.rs`.
- Blood owner module `apps/host-blood/src/toolkits/workspace/scan.blood`
  and adjacent tests. Reuse `files.blood` and `paths.blood` for
  authority and containment. Report additions to shared services.

Port Rust read, ls, find, and grep behavior remaining beyond
`workspace.read_text` and `workspace.search_text`. Include bounded
pagination or truncation, text ranges, deterministic ordering, Git
ignore behavior and the Project or Worktree selected by the active
grant. First check uses a fixture with ignored files, two Projects
and a symlink. Assert permitted output and refusal outside the
granted directory. Keep existing write and permission behavior.
