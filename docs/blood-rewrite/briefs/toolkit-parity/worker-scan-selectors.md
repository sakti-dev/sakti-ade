# Worker scan selectors and defaults

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/transport/worker_scan.blood` | Start with `worker_scan_project` and `worker_bound_scan`. Both Full Access and Restricted must resolve only the Host-issued grant. |
| `apps/host-blood/src/toolkits/workspace/scan.blood` | Existing request DTOs and default limits. Change only scan request handling for a demonstrated Rust difference. |
| `apps/host/src/toolkits/workspace/paths.rs` and `scan.rs` | Compare `PathPolicy::project`, `resolve_read` and `scan::execute`. |
| `apps/host-blood/src/transport/__test__/restricted_scan_tests.blood` | Extend the existing selector and scan fixtures. Parent runs checks. |

The Worker currently compares the explicit selector to its granted Project
ID only. Rust also resolves an exact display name. Carry the current name
from trusted grant metadata if available. Compare omitted selectors, exact
IDs, exact names, foreign Projects and omitted scan arguments. Preserve
Project/Worktree and restricted mount fences. Keep external absolute reads,
regex, write tools and multi-Project roles outside this lane. If metadata
must come from another module, report the exact call site to integration.
Use the existing dispatcher as the starter. Translation is unnecessary for
this selector and grant wiring. Own `worker_scan.blood` and adjacent tests,
plus the scan DTOs if needed. Parent handles compilation, Iroh and commit.
