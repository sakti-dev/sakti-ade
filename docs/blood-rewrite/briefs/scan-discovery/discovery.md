# Workspace tool declarations

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/toolkits/codemode/workspace_documents.blood` | Start with `workspace_documents`. Own this file and focused tests. |
| `apps/host/src/toolkits/codemode/catalog.rs` and `crates/runtime-contract/src/prompts` | Match the Workspace names, descriptions, argument and reply schemas for read, ls, find, grep, write, edit, hashline_edit, apply_patch and Git. |
| `apps/host-blood/src/toolkits/codemode/discovery.blood` | Reuse the active-grant filtering. Parent wires the document list into `process.blood`. |

Compare schemas with Rust and note any callable Blood differences that need
a runtime follow-up. Test namespace queries and withholding an ungranted
declaration. Starter is handwritten from Rust's read schema. JSON document
assembly has no useful typed translator target.
