# Capability and dispatch

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/workers/restricted_capability.blood` | Keep generated conjunction with named fields. |
| `apps/host-blood/src/workers/restricted_contract.blood` | RestrictedCapability and WorkerDispatch. |
| `.scratch/blood-rewrite/restricted-worker/typed/translation.json` | Typed result. |
| `apps/host/src/workers/execution/{capabilities,dispatch}.rs` | Runtime readiness and exact mode admission. |

Own restricted_capability.blood and colocated tests. Expose
`select_worker_dispatch(mode: delivery.PermissionMode, capability:
Option<RestrictedCapability>, ready: bool) -> WorkerDispatch`.
Full Access selects the existing native route when ready. A restricted
selection needs the exact restricted descriptor and ready runtime.
Keep missing/invalid capability distinct from temporary unavailability.
The parent supplies capability from trusted runtime construction. No
transport or provider launcher edits in this lane. Test all three modes
and missing, invalid and unready capabilities first. If practical run
the existing agnogad verifier over the projected boolean guard.
