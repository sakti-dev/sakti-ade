# Hashline stale anchors

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/toolkits/workspace/hashline_recovery.blood` | Keep `hashline_recovery_offset` and implement the bounded unchanged-line mapping and recovery checks here. |
| `apps/host-blood/src/toolkits/workspace/hashline_edit.blood` | Own the stale branch in `apply_single_file_edit`. Apply recovered hunks against current text. Preserve warnings, diff and result fields. |
| `crates/hashline-edit/src/modes/hashline/recovery.rs` | Match `try_recover`, `remap_edits`, surrounding context and duplicate-anchor refusals. Compare unchanged-offset and moved-anchor warning selection. |
| `.scratch/blood-rewrite/toolkit-contracts/paint/src/recovery_offset.blood` | Paint2blood draft retained in the target, with 300 matched inputs and zero differences. Typed translation is unnecessary for this extracted helper. |

Own these two source files and focused recovery tests. Retired or unknown
tags and rewritten targets must still refuse. Include a valid intervening
line insertion, ambiguous repeated text, changed context, and multiple
valid hunks. Report unsupported Rust cases explicitly, including syntax
oracle behavior where applicable. Coordinate with diagnostics through
existing error variants. Parent owns dispatch and E2E.
