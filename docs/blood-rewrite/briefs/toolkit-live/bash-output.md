# Saved Bash output

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/toolkits/codemode/bash_output_contract.blood` | Bind `BashOutputStore` for the parent and keep byte-level identities compatible with persisted receipts. |
| `apps/host-blood/src/toolkits/codemode/bash_output_rules.blood` | Keep `valid_bash_output_id` from the reviewed `ba.py --rustc` translation. |
| `apps/host/src/toolkits/codemode/store/bash_output.rs` | Reference the saved output receipt, owner, bounded spool, eviction and recovery. |
| `apps/host/reylo/schema.sql` | Reuse the Rust output schema and persistence constraints where possible. |

Own new `codemode/bash_output.blood` and `codemode/__test__/bash_output_tests.blood`.
Implement bounded append, finalize, owner-checked replay and startup recovery.
Accept Mission, turn, Project and verified root/cwd identities from the caller.
Output IDs are keys rather than authority. Keep reads descriptor-relative and
trim output according to the Rust contract. Provide a streaming seam for the
launcher and report it in the handoff. Preserve the existing receipt when a
retry reopens it. Report required migration changes to the parent.

Start with receipt publication and reopen in a second store against a real
spool. Verify scope and directory changes refuse replay. Report any remaining
filtering and running-output behavior with the first check needed to close it.
