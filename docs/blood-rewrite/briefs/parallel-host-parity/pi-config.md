# Pi model config ownership

Read `AGENTS.md` and the shared briefs guidance. Own the descriptor-based
Pi model config read and focused tests. Parent owns integration and E2E.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/workers/capabilities.blood` | Start at `pi_source_metadata_allowed` and `pi_read_source`. Keep the regular-file, size and write-mode policy. |
| `apps/host/src/harnesses/providers/pi/config.rs` | Match `read` for descriptor metadata, owner and bounded read. This is platform I/O wiring with no suitable translator input. |
| `apps/host-blood/src/toolkits/workspace/bash.blood` | `lab_read_bounded_text` demonstrates fstat and a bounded read on one descriptor. |
| `apps/host-blood/src/projects/workspace_views.blood` | `view_observe_raw` demonstrates opening a path with `.ReadNonBlockNoFollow`. |
| `apps/host-blood/src/workers/__test__/capabilities_tests.blood` | Extend the disposable Pi profile cases. |

Read from one opened descriptor with no-follow and nonblocking flags.
Validate its file type, size, mode and owner UID against the process's
effective UID before reading. Use the same descriptor for the capped read
and close it on every return. Keep the existing absent-profile behavior
and never expose model credentials in errors or logs. Use the existing
`std.sys.stat_uid` adapter and choose the narrowest existing runtime seam
for effective UID. Exercise a mismatched UID with a narrow injected
policy test when an unprivileged test cannot chown. Cover normal owned
files, symlinks, group/world writable files and the upper size bound.
Report any still-needed native wiring and wait for the parent to assign
the shared checkout's build and test slot before compiling.
