# Bash spool retention and recovery

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/toolkits/codemode/bash_output.blood` | Keep the named receipt cap, owner-scoped lookup and descriptor-bound file checks. Compare eviction and ensure rollback cannot unlink a receipt that is still committed. |
| `apps/host/src/toolkits/workspace/bash.rs` and Rust Code Mode output storage | Inspect reservation, retention and startup recovery semantics. Match the observable behavior of committed receipts. |
| `apps/host-blood/src/toolkits/codemode/__test__` | Extend Bash output store tests at the begin, finish, describe, read and recover seams. |

Eviction currently unlinks before commit, so a rollback can leave a row
with no output. Preserve the old receipt through failure and reap retired
private files after commit or startup recovery. Keep writes and cleanup
bound to the private opened directory and the recorded file identity.
Cover rollback, interrupted writers, cap handling and unchanged replay
ownership. No shell, process launcher or transport changes. The starter
extracts the existing cap; the transaction and filesystem effects do not
have a useful typed translation.
