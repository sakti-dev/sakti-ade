# Project Clone

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/projects/clone_contract.blood` | Shared DTO/error and adapted valid_clone_leaf. Apply the validator after URL parsing and suffix stripping. |
| `.scratch/blood-rewrite/host-capabilities/typed/port.blood` | Translated valid_clone_leaf. In-place version keeps the byte predicate and drops temporary vector allocation. |
| `apps/host/src/projects/clone.rs` | Rust clone parity including scheme, arguments, deadline and cleanup. |
| `apps/host/src/http.rs` and `crates/protocol/src/project.rs` | Request and status parity for POST /v1/projects/clone. |

Own projects/clone implementation, its focused tests, and a separate
transport/project_clone_wire.blood. Parent owns iroh.blood. Register a completed
checkout through the existing Project registry. Accept HTTPS/SSH and an absolute
existing destination directory per Rust policy; use argv-only Git, disable hooks
and prompts, limit submodule and protocol behavior, and bound the command.
Reserve the destination without overwriting existing data. On failure, remove
an empty directory created by this operation; preserve user data and report
remaining partial output through the existing failure code. First test invalid
URL/name never starts Git, existing destination remains intact, and a fake
runner permits registration only on success. Document recovery when cloning
succeeds but registry write fails.
