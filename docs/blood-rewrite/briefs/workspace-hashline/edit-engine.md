# Single-file hashline edit engine

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/toolkits/workspace/hashline_edit.blood` | Keep the outcome shape and differential-checked replacement/cut header formatters. Implement the parser and a pure single-file application step. |
| `apps/host-blood/src/toolkits/workspace/hashline_read.blood` | The read lane owns the snapshot type, tag validation and normalized content tags. Use the existing type and coordinate interface changes with the parent. |
| `crates/hashline-edit/src/modes/hashline/{mod,parser,input,apply}.rs` | Follow `peek_single_section_path` and `apply_single_file_edit` for the single-file tool. Use the original parser tests for accepted and refused forms. |
| `apps/host/src/toolkits/workspace/fs.rs` | Match the success payload and input refusals. Parent handles Worktree path validation and persistence. |

Own `hashline_edit.blood` and focused tests. Start with one ordinary
`PUT 2.=2:` hunk and show the changed text and reply fields before expanding
to the other accepted syntax. Parse before opening a file. Receive the
selected issued snapshot and current text from the caller. Preserve the
Rust unknown-tag, stale-tag, and unseen-line distinctions. Keep layer
interfaces free of filesystem effects and defer writes until the whole edit
succeeds. Include invalid tag, stale and untouched output cases. Report
remaining Rust forms individually if any need a separate slice, what starter
code was reused and which test first validated the working path. Leave
execution over Iroh to the parent.
