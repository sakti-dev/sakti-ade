# Bash command and filter receipts

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/transport/worker_bash.blood` | Start at `worker_bash_pipe_error`. Own receipt projection for command and saved-output filters. Both Worker modes share these functions. |
| `apps/host/src/toolkits/workspace/bash.rs` | Match `execute` behavior for an incomplete command, unavailable filter, timeout, interruption, and filter exit status. |
| `apps/host-blood/src/toolkits/workspace/bash.blood` | Use the existing launcher receipt and shared deadline. Coordinate with the parent before changing the launcher or exported receipt. |

For an admitted pipe that cannot run, keep the original output ID,
return an explicit pipe status with null exit code, and provide the
filter failure message. Match exit 0, 1 and greater than 1, preserve
original truncation, and share the command's deadline with a dependent
pipe. Recheck cancellation and current Worktree identity before returning
bytes. No changes to Bash admission or environment policy. Focus tests on
the reply seam with disposable Git and approved filter inputs. The starter
is adapted from existing Blood error variants.
