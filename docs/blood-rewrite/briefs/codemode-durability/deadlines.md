# Role deadlines and cancellation

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/toolkits/codemode/deadlines.blood` | Keep `script_timeout_ms` and stage the role-aware normalization against the actual grant. |
| `apps/host-blood/src/agents/codemode_bridge.blood` | Audit the lifetime of a `TurnGrant` and time consumed before a provider script is admitted. Use the remainder consistently. Own bridge and deadline tests. |
| `apps/host/src/toolkits/codemode/{roles,supervisor}.rs` | Compare shell-capable default 120s/max 600s, other roles default 60s/max 300s, requested minimum 1s and enclosing deadline. |
| `apps/host-blood/src/toolkits/codemode/contract.blood` | Reuse `MAX_SCRIPT_TIMEOUT_MS` as the absolute process ceiling. Helper lane owns process and frame edits; parent owns composition. |
| `.scratch/blood-rewrite/codemode-durability/blood-timeout/{port.blood,translation.json}` | `ba.py translate --rustc` emitted the deadline clamp with no TODOs. Its optional input does not have a numeric verification ABI, so compare runtime behavior with focused tests. |

Preserve exact provider reply IDs and the grant's cancellation checks.
Exercise requested and default budget, zero remaining time, a shell turn,
a read-only turn, and repeated calls on one enclosing turn. Do not extend a
turn by refreshing its budget for each script. Deduce actual start and
deadline from the Host role entry points, and report any layer that still
needs parent wiring. No changes to the new Bash or web tools.
