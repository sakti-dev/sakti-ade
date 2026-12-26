# Project workspace reader

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/toolkits/workspace/views_contract.blood` | Implement `WorkspaceRead.Git` and `RegisteredWorkspace.Sqlite(path: str)`. |
| `apps/host-blood/src/projects/workspace_views.blood` | Keep the typed path-hex starter for raw Git path identity. |
| `.scratch/blood-rewrite/project-workspace/typed/{port.blood,translation.json}` | `path_hex` generated from the reference display-independent hex rule. The in-place helper removes generated temporaries. |
| `apps/host/src/missions/diffs/{project,wire}.rs`, `crates/mission-diff/src/worktree_files.rs` | Registered checkout and exact wire shapes, text/list limits and path rules. |
| `apps/host-blood/src/projects/checkout.blood`, `src/plan/exploration_evidence.blood` | Guarded Git and immutable object reads. |

Own `apps/host-blood/src/projects/workspace_views.blood` and
`projects/__test__/workspace_views_tests.blood`.
Project lookup validates the registered canonical root and Git common
directory before constructing a private ViewRoot. Live files list tracked
and unignored regular files, preview UTF-8 up to 256 KiB, and refuse
unsafe paths. Use the existing checkout guard, no shell interpolation,
and read-only Git with bounded output/deadlines and raw path identity.
Never follow symlinks or read Git metadata as file previews. Handle
checkout replacement safely and report bounded truncation.

Also support ViewRoot.commit for the Mission lane: read the chosen commit,
compare it against base_commit and report empty staged/unstaged/untracked
sections from the committed view. Live Git uses captured HEAD and splits
base-to-HEAD, staged, unstaged and untracked. Preserve partial metadata
and incompleteness when a patch cannot be shown. First prove a modified
registered checkout returns different live and committed file views.
Then cover dirty sections, path rejection and missing checkout.

Handoff: report focused checks, what generated behavior you kept, what
took the most iteration, and what example would have helped. If no
translated body was useful, report the first runnable check.
