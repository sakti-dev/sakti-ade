# Canonical managed script request

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/toolkits/scripts/tool_contract.blood` | Keep `parse_canonical_script_args` and reuse `ScriptRequest` from `contract.blood`. The caller supplies only the action and optional script ID. |
| `apps/host-blood/src/toolkits/scripts/manage_tool.blood` | Reuse admission, manifest discovery and process supervision. Add a canonical `script.manage` adapter resolving Project from live grant, while keeping the legacy `manage_script` shape. |
| `apps/host/src/toolkits/scripts/mod.rs` | Follow `invoke_codemode` and `execute` for single-mount Build Worker, Leader Build, run state, failures and response shape. |
| `apps/host/src/toolkits/codemode/catalog.rs` | Tool name and declaration are in `manage_script_doc`. |

Own the scripts module and focused tests. Preserve the attempt-generation
fence and use the exact proposal/reservation data when selecting a Worktree.
For Leader Build, report required binding support when the current Blood
role model cannot express a Rust grant. Do not grant equivalent write
access to a different role. Start with status and missing script ID, then
verify a fake run and refusal with a stale generation. Leave shared
dispatch, live approval integration and Iroh to the parent. Report starter
reuse and exact checks. The starter is handwritten from Rust's serde
request and the existing Blood action enum.
