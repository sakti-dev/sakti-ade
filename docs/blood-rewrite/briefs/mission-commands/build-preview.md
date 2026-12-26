# Build preview and reviewed Specification changes

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/transport/build_preview_wire.blood` | Implement the two GET routes. |
| `apps/host-blood/src/missions/build/{admission,sqlite}.blood` | Read approved revision and reuse base/check/worktree admission logic. Own a separate preview module. |
| `apps/host/src/missions/build/http.rs` | `preview` and `changes` call reviewed-check, locations and reviewed-change behavior. |

Port GET `/v1/missions/{id}/build-preview` and
`/v1/missions/{id}/specification/changes`. Start with an approved
revision in a disposable Git Project on a named branch. Assert the
preview contains the actual pinned commit and check state, and that
neither request authorizes a Build or mutates Git. Exercise an
unapproved revision, moved worktree and already-started Build for
Specification changes. Logic is largely storage and Git orchestration,
so use the disposable fixture as the first check.
