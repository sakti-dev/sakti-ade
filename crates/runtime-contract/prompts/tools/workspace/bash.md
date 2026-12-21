Execute a shell command in the selected sandboxed worktree (includes a read-only Git view for git status/diff/log/show).

No network or host home; Git writes fail closed. Nonzero exit is returned as data.

{command:'git status --short'}