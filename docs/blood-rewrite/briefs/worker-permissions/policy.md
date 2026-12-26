# Policy and parity

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/workers/permission_policy.blood` | Keep generated policy as the Rust-name rule. |
| `apps/host-blood/src/workers/permission_contract.blood` | Existing WorkerToolPolicy result enum. |
| `.scratch/blood-rewrite/worker-permissions/typed/translation.json` | Two translated bodies, no TODOs. |
| `apps/host/src/toolkits/codemode/approvals.rs` | Reference mutation and needs_approval. |

Own the policy module and its colocated tests. Expose
`worker_tool_policy(mode: delivery.PermissionMode, tool: str) -> WorkerToolPolicy`.
Read/search are allowed across modes. Map `workspace.write_text` to Rust
`write`, require approval in AskForApproval and allow it in AcceptEdits.
Reject every unknown Worker tool, including bash and script.manage, even
though Rust supports them elsewhere. Do not expand the grant. Unit test
the matrix of three modes and known/unknown tool names first. If practical,
use the existing pinned agnogad verifier
`.scratch/blood-rewrite/plan-to-delivery/blood-anything` with thin adapters
around the two actual rules and a held-out matrix. The Rust-name rule and
Worker's restricted tool catalog are distinct check domains.
