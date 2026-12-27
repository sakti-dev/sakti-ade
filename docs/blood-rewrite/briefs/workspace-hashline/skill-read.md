# Canonical skill selection and reading

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/skills/read_tool_request.blood` | Keep `read_skill_list_offset` and the page limit. Complete strict selection of list, name, and name plus path requests. |
| `apps/host-blood/src/skills/delivery.blood` | Preserve the existing ID and Project arguments and revision pins. Extend this Worker seam to serve canonical inputs through the same grant. |
| `apps/host/src/toolkits/skill_reader.rs` | Match `invoke`, positive metadata inventory ordering, paging and bounded replies. The Rust entry name is `read_skill`. |
| `apps/host-blood/src/skills/workflow.blood` and `apps/host-blood/src/transport/plan_exploration_runtime.blood` | Find the existing pinned name lookup and supporting-file reads. |

Implement the covered Worker surface and identify other role bindings that
need the same adapter. A listing must include only skills visible to the
caller's grant. Use the pinned revision for the read and honor current
enablement. Preserve exact error/status semantics for the Rust shapes.
Write focused tests with the existing fake authority. Report reused code and
the first check that proved it. The parent owns shared grant wiring and Iroh.
The starter is handwritten from the Rust limit and existing Blood integer
helpers. The request depends on serde and inventory state, so no typed
translation was used for this slice.
