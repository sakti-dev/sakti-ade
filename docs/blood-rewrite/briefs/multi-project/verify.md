# Review all Project candidates

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/delivery/contract.blood` | Implement `Verifier.Host` and the prepare/verify split. |
| `apps/host-blood/src/missions/verify/{check,review}.blood` | Reuse the pinned check sandbox and strict tool-free ACP verdict. |
| `apps/host-blood/src/missions/integration/combined.blood` | Reuse candidate construction from immutable pins. |
| `apps/host/src/missions/verify/{git,check,review,store}.rs` | Reference exact candidate, combined verdict, and prior merged receipts. |

Own `verify/multi_*.blood` and `verify/__test__/multi_*_tests.blood`.
Prepare resolves each Project's registered checkout, pins the Mission ref and
target and builds the exact combined candidate. For an already-merged Project,
verify its receipt and include that commit in the read-only evidence. The runtime
supplies a complete graph and frozen approved specification. Run each applicable
approved sandboxed check on its exact candidate and give one reviewer all
target-relative diffs and pinned IDs. Do not mount workspace tools or return
private paths in the verdict. Refuse a changed pin, unresolved conflict, failed
check, malformed verdict, and unsupported check shape. First test: two Project
pins enter one review prompt and a failure on the second candidate blocks.
The integration owner persists the verdict and review ID.
