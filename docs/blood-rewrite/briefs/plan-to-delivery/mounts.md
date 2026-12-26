# Scope Specify to all Mission Projects

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/specify/run.blood` | Generalize `prepare_mount` and `TurnAccess` from one Project to all members. |
| `apps/host-blood/src/missions/specify/sqlite.blood` | Reuse the saved Mission membership reader and the turn fence. |
| `apps/host-blood/src/projects/onboarding/worktree.blood` | Reuse managed worktree provision/reopen and separate Git object stores. |

Own `specify/run.blood`, a membership reader in a new
`specify/multi_members.blood`, and colocated mount tests. Preserve the
single-Project draft location. For multi-Project mounts use a distinct
directory per Mission and Project, bound to the saved membership and
the active turn. Resolve each checkout through the registry, reject
aliased Git stores, and keep paths private. Allow Code Mode to read
both Projects and save one proposal. Refuse any ungranted Project and
stale turn before returning its mount. Reuse existing tools and staging.
First test: one turn can read both authorized mounts and refuses a third
Project and a stale attempt.
