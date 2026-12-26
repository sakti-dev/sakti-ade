# Restricted Bash admission

Base `de6df827`. Read AGENTS.md and the shared worker guidance. The parent owns
headless Iroh acceptance. Use Forge for Rust verification and coordinate builds.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/transport/restricted_bash.blood` | Extend `restricted_bash_action` and use the proven Authorization for execution. The implementation starter is in the target file. |
| `apps/host-blood/src/transport/worker_bash.blood` | Reuse parsing, command/replay handling, saved spool and deadlines. Refactor shared code as needed. |
| `apps/host-blood/src/workers/permission_continuation.blood` | Reuse stable ID, generation check and one-time consume. Factor a seam for an already-validated action. |
| `apps/host/src/toolkits/workspace/bash.rs` and `apps/host/src/toolkits/codemode/approvals.rs` | Compare target identity and the rule that Bash requires consent in Ask For Approval and Accept Edits. |

Wire Bash into the Restricted Worker runtime only through the existing
durable Worker permission gate. Opening an approval returns pending without
holding the helper open. A retry must prove the same pinned target and
exact command or filter, then consume one Host-issued decision before
launch. Changed cwd, generation, or argument requires new consent.
Plain saved-output replay must be owner-checked and may be read-only.
Keep public replies limited to existing safe fields. Keep the Full Access
path working. Do not change the public mode-switch route.

Focus checks on pending, denied, and consumed decisions, changed target
identity, and no effect until consent. The parent will exercise the fake
ACP and Iroh scenario. Report checks and remaining parity gaps.
No translator was used for this starter because the slice primarily
composes existing Blood descriptor and transaction APIs.
