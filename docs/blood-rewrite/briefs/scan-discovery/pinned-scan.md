# Workspace scan against pinned Git evidence

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/toolkits/workspace/pinned_scan.blood` | Extend `pinned_scan_listing` into typed read, ls, find and grep entry points. |
| `apps/host-blood/src/toolkits/workspace/views_contract.blood` | Use Host-issued `ViewRoot.commit` and committed tree data. |
| `apps/host/src/toolkits/workspace/scan.rs` | Match the pinned tree read, scan paths, ordering, paging, binary hints and bounds. |

Own the pinned module and focused fixtures. Never derive the commit from
tool arguments. Use the existing committed tree backend or add an isolated
adapter in your file. Ask the grep lane for any matcher seam and avoid
editing `scan.blood`. Exercise a disposable checkout whose current HEAD and
working file diverge from the pinned revision. Parent connects runtime
grants and verifies via Iroh. The in-place starter uses the existing Git
view service. No suitable typed translation for that dispatch boundary.
