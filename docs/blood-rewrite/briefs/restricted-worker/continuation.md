# Continue exact approved calls

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/workers/permission_dispatch.blood` | Existing validation and HostPermission.New/Existing. |
| `apps/host-blood/src/workers/permission_store.blood` | Generation and one-shot consent fence. |
| `apps/host-blood/src/workers/permission_contract.blood` | Run/action identity. |
| `apps/host-blood/src/toolkits/codemode/process.blood` | Each helper run is short and bounded. |

Own permission_dispatch.blood, a new permission_continuation.blood if
needed, and colocated tests. Expose a Host-side tool dispatcher layer
`RestrictedWorkerTools(db_path: str, run: PermissionRun)` implementing
Code Mode ToolDispatcher. Reuse the raw Worker tools under a distinct
downstream service or factor the tool invocation into a shared function.
Keep existing low-level APIs and coordinate any edit to the store with
the parent. Use a Host-selected ID for the same validated action in the
same run. Do not trust a permission ID from JS. Return pending immediately
so a later matching helper call can claim consent. A Deny is observable
and never applies the action. An exact successful action gets one effect.
Interrupted generations require fresh approval; no background replay of
saved writes. Avoid holding a helper or database lock while a human
decides. Test pending, exact retry, changed args, deny, and old generations
with a counted effect. Parent owns provider turn orchestration and E2E.
