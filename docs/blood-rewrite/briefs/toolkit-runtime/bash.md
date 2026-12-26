# Scoped Bash

- Rust reference `apps/host/src/toolkits/workspace/bash.rs` and
  `apps/host/src/toolkits/codemode/store/bash_output.rs`.
- Own `apps/host-blood/src/toolkits/workspace/bash.blood` and
  adjacent tests. Reuse scoped `Access`, sandbox and process
  cancellation patterns. Parent owns turn integration.

Port the bounded local shell operation using the existing Rust
confinement contract. Separate launch from permission decisions with
an explicit Host-issued authorization. Fail closed if the sandbox
cannot launch. Scope the Worktree, keep the environment minimal and
reap on timeout or cancellation. Test with a simple local read command
and an approved disposable file write. Report output storage
requirements and any remaining job-control operations. No suitable
typed candidate was found in the sandbox and process orchestration.
