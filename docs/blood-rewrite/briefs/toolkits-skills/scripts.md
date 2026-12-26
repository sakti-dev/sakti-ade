# Project-scoped manage_script

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/toolkits/scripts/tool_contract.blood` | ManageScriptArgs, ScriptWorkspace and ManageScriptResult. |
| `apps/host-blood/src/toolkits/scripts/manage_tool.blood` | In-place typed switch for control versus status. |
| `apps/host-blood/src/toolkits/codemode/role_contract.blood` | ToolkitAuthority.binding rechecks current turn and generation. |
| `apps/host-blood/src/toolkits/scripts/{contract,discovery,runs}.blood` | Reuse discover/resolve and script run operations. |
| `.scratch/blood-rewrite/toolkits-skills/typed/{port.blood,translation.json}` | is_control_action translated as strings and adapted to the Action enum. |
| `apps/host/src/toolkits/scripts/mod.rs::invoke` | Named script control in a Host-resolved worktree. |

Own `manage_tool.blood` and `scripts/__test__/manage_tool_tests.blood`.
Expose `manage_script(scope: RunScope, args_json: str) -> ToolReply`
requiring ToolkitAuthority, ScriptWorkspace, ScriptDiscovery and
ScriptRuns. Check the live binding and assigned Project before discovery.
Use the existing manifest rules with a verified private attempt workspace.
Require a scoped script ID for mutations and check project prefix and
actual resolved identity. Keep the script scope key separate from UI
Project/Mission runs and isolate it by Mission, attempt and generation.
Do not accept cwd, command, env, or script source from ACP. Recheck the
authority immediately before a mutation. A stale or cross-Project
invocation must never call the supervisor. First test a fake launch,
foreign Project, changed generation, and malformed action. Do not depend
on the grant lane compiling, or edit Worker runtime files.

Handoff: include focused checks and results, what generated behavior
you kept, the slowest iteration, and which example would have helped.
If translation was unsuitable, name the first runnable check.
