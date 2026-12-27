# Project selectors for canonical mutations

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/toolkits/workspace/project_selector.blood` | Keep the `workspace_project_matches` starter for a single granted Project. Resolve the registered name from Host state when needed. A selector never widens the current grant. |
| `apps/host-blood/src/toolkits/workspace/{canonical_edit,canonical_write,canonical_patch,hashline_tool}.blood` | Accept optional `project` in the four strict tool requests. Preserve legacy serialized bytes for omitted selectors, reply shapes, and shell-free Worktree access. |
| `apps/host/src/toolkits/workspace/{paths,fs,apply_patch}.rs` | Compare Project ID, exact name, default selection, and invalid selectors. Worker grants contain one Project. Keep unsupported roles as open items. |

Own these modules and focused tests. Give the parent the validation seam
for Full Access and Restricted admission. Parent owns dispatch, approval
identity, documented schemas, and Iroh fixtures. Use the bound Project for
all effects. Refuse unknown selectors before preparing any write or
opening an approval. Compare existing calls without selectors and report
any change to canonical serialization.
