# Helper store protocol

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/toolkits/codemode/frame.blood` | Start with `eval_frame_with_store`. Add optional snapshot and delta to the matching protocol frames; keep decoding frames from helpers that omit both. |
| `apps/host-blood/src/toolkits/codemode/process.blood` | Add `execute_process_with_store(program, script, snapshot) -> StatefulOutcome`, preserving the existing wrapper. `StatefulOutcome` carries `outcome: Outcome`, `status: FinishStatus` and `store_delta: Option<StoreDelta>`. No SQLite access here. |
| `apps/host-blood/psychoscript-helper/{main,runtime}.blood.in` | Implement the existing script globals `load(key)` and `store(key,value)` over one run-local snapshot. Export a delta on success only. |
| `crates/codemode-helper/src/{ipc.rs,prelude.js,state.rs}` | Match JSON serialization, undefined deletion and absent-load behavior, malformed input handling, limits and successful delta shape. |

Use the shared `StoreEntry` and `StoreDelta` records. Script globals
must be synchronous with respect to the script, see writes made earlier
in the same run, and operate without changing the Host tool catalog.
Preserve frame size limits, cancellation and the existing tool dispatch
prefix. Apply the shared maximum timeout cap in the process and helper
checks if needed by the deadline lane. Parent owns SQLite wiring and the
end-to-end helper rebuild. Focus tests on the real helper boundary and
compatibility with frames that omit store fields. Wire assembly and VM
host integration have no useful typed translation.
