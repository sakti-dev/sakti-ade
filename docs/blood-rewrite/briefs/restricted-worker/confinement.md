# Confined process launch

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/workers/restricted_contract.blood` | RestrictedProvider and RestrictedLaunch shapes. |
| `apps/host-blood/src/harnesses/providers/vibe/acp.blood` | ACP adapter already accepts a launch program, args and session cwd. |
| `apps/host/src/missions/verify/check.rs` | Existing bwrap process boundary and failure behavior. |

Own `apps/host-blood/src/workers/restricted_launch.blood` and colocated
unit tests. Implement `restricted_launch(provider: RestrictedProvider) ->
RestrictedLaunch` with Fs as needed and delivery.Error. Build a verified
bubblewrap argv with isolated namespaces, clean env, private writable tmp,
read-only explicit runtime closure and bounded stdio ACP. No worktree,
Host database, credential files, host sockets or inherited network in the
child. Check absolute paths and canonicalize roots. Reject broad host
mounts, symlinks escaping the allowed runtime roots and missing executables.
Fail closed if launcher/user namespaces are unavailable. Use an explicitly
configured trusted launcher. Keep the existing Vibe adapter API. First
test that launch specs exclude worktree and ambient host directories.
A focused subprocess fixture can confirm namespace and file access. Parent
owns separate-process Iroh E2E. Use the existing ACP layer as the starter.
