# Restricted Worker scan grant

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/transport/worker_scan.blood` | Reuse the new `worker_bound_scan` entry point for the Host-issued Project. Validate the optional Project before a service call. Preserve anchored read behavior. |
| `apps/host-blood/src/transport/restricted_runtime.blood` | Bind and advertise read, ls, find and grep through the existing Restricted Worker dispatch. |
| `apps/host-blood/src/workers/{permission_policy,permission_dispatch}.blood` | Admit the three additional reads without a permission row, while retaining live-run and scope checks and strict request decoding. Own only scan arms and their focused tests. |
| `apps/host/src/toolkits/{codemode/roles.rs,workspace/scan.rs}` | Compare BuildWorker read grants, request bounds, and Worktree read semantics. |

Refuse foreign or malformed scan requests before invoking downstream tools.
Use the shared scan argument records, preserve the Restricted shell and
mutation policy, and test refusal plus allowed scans in both Restricted
modes. Parent adds the fake-ACP Iroh scenario. Coordinate any shared
decoder changes with the parent. Report remaining Rust parity gaps.
