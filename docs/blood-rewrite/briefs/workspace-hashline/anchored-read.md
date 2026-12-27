# Anchored reads and snapshots

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/toolkits/workspace/hashline_read.blood` | Keep `HashlineSnapshot`, `format_hashline_header` and `is_hashline_snapshot_tag`. Add Rust-equivalent tag calculation, snapshot provenance and anchored page formatting here. |
| `apps/host-blood/src/transport/worker_scan.blood` | Read the current raw paging and mount rules. Report the exact scope needed for dispatch. The parent owns this file. |
| `crates/hashline-edit/src/store.rs` | Match BOM/LF and trailing whitespace normalization, XXH32 tag, retained versions, path identity and displayed-line tracking. |
| `crates/hashline-edit/src/modes/hashline/mod.rs` and `apps/host/src/toolkits/workspace/scan.rs` | Match `format_anchored_read` and the Worktree read format and paging rules. |
| `.scratch/blood-rewrite/workspace-hashline/paint/src/format.blood` | Differential-checked formatter and tag-domain starter. |

Own `hashline_read.blood` and its focused tests. Expose
`hashline_content_tag(text: str) -> str` over the normalized text and report
the store interface, including the per-session owner, before making a caller
edit. Reuse an established XXH32 implementation if one is already available
through Blood. Keep the retained state bounded. Test BOM, CRLF, trailing
whitespace, non-ASCII text, partial-line paging and multiple snapshots of one
path. Distinguish a never-issued tag from a retired tag. Report how much of
the starter was reused, the first useful check and what needed iteration.
Follow the shared briefs guide for build coordination and leave Iroh to the parent.
