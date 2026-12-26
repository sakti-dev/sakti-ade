# Role toolkit grants

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/toolkits/codemode/role_contract.blood` | Use ToolkitBinding and ToolkitAuthority. |
| `apps/host-blood/src/toolkits/codemode/role_grants.blood` | Keep the translated Project equality guard. |
| `apps/host-blood/src/toolkits/codemode/{catalog,provider_contract}.blood` | Reuse TurnGrant and existing binding names. |
| `.scratch/blood-rewrite/toolkits-skills/typed/{port.blood,translation.json}` | same_worker_project lowered directly. |
| `apps/host/src/toolkits/{mod.rs,codemode/catalog.rs}` | Role grants and allowed invocation boundaries. |

Own `role_grants.blood` and `codemode/__test__/role_grants_tests.blood`.
Expose `role_grant(binding: ToolkitBinding, timeout_ms: u64) -> TurnGrant`
and `authorize_project(binding: ToolkitBinding, project_id: str, control: bool) -> ()`
with ToolkitError on denial. Plan has scoped read/search only, Specify
has workspace reads/writes and propose, Worker has scoped reads/writes,
Verify has no tools. Add read_skill only when allow_skills is set and
the role is eligible. Add manage_script only for a Worker with
allow_script_control; control must reject other Projects and need a
valid run generation field. Validate malformed bindings at grant creation
or reject them with an empty grant. Keep unsupported capabilities
absent. The parent checks live generation and creates ToolkitAuthority.
First test role matrix and Worker scope. Verify all output names map to
unique JS globals and use the exact existing names for ordinary tools.

Handoff: include focused checks and results, what generated behavior
you kept, the slowest iteration, and which example would have helped.
If translation was unsuitable, name the first runnable check.
