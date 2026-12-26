# Bash confinement

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/toolkits/workspace/bash.blood` | Keep `Bash.launch(Authorization)` and Host-issued authorization. Own this file and `workspace/__test__/bash_tests.blood`. |
| `apps/host/src/toolkits/workspace/bash.rs` | `tree_ok`, `mount_ro_git_view`, `sandbox_at` and `ApprovalTarget` define descriptor pinning and the allowed Git view. |

Replace named Worktree mounts with descriptor-pinned confinement. Verify
root and cwd identities, preflight the worktree tree, and preserve the
read-only Git view without importing common-dir config or hooks. Keep
network isolation, a minimal environment, bounded output and process reaping.
Report the verified root and cwd identity bytes for `BashOutputOwner` in
`codemode/bash_output_contract.blood`. Shared native changes go through
the parent if Blood's process API needs a narrowly scoped descriptor adapter.

Start with a disposable Worktree preflight that rejects a hard-linked file.
Then cover swapped directory identity, a normal Git status command and
read-only behavior. A missing launcher or unavailable confinement fails
closed. Report which cases successfully started real bubblewrap.
