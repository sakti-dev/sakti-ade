# Canonical exact edit

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/toolkits/workspace/canonical_edit.blood` | Keep `canonical_edit_first_line` and the result record. Add strict canonical parsing and a reusable workspace adapter. |
| `apps/host/src/toolkits/workspace/fs.rs` | Match `normalize` and `edits`, including shorthand, aliases, stringified arrays, edit overlap, BOM and line endings. |
| `apps/host-blood/src/toolkits/workspace/structured.blood` | Reuse `apply_text_edits` where its behavior matches. Keep the existing Workspace tool ABI. |

Own the new file and focused tests. Expose a strict parsed request and a
tool adapter taking the bound Project, scope and existing snapshot store.
Do not edit shared dispatch or Files. Match exact diff format for focused
fixtures and record gaps. The starter is a direct port of the Rust
byte-prefix line count. Alias normalization depends on serde and has no
suitable standalone typed input. Parent owns ACP and approval wiring.
