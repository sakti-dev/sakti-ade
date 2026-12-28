# Role-specific subagent discovery

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/toolkits/codemode/leader_documents.blood` | The existing `subagent.run` declaration is the in-place starter. Its text and schema are currently shared by every caller. Leave the separately integrating proposal declaration intact. |
| `apps/host-blood/src/toolkits/codemode/process.blood` | Inspect `invoke_granted` and carry authoritative role information from the script scope when selecting the declaration. Confirm scope is sufficient before changing shared interfaces. |
| `apps/host/src/plan/codemode.rs` and `apps/host/src/missions/specify/bindings.rs` | Port the live Captain and Leader declarations using their referenced prompt copy and schema. Verify Owner and Project scope still filters discovery. |

Own role-sensitive discovery for `subagent.run` in the two Blood modules
and adjacent focused tests. Use the existing declaration as the starter.
Use manual extraction for the Rust prompt/JSON constants. Keep the
dispatcher, grants, execution, and recovery paths unchanged. Compare
Captain and Leader separately and verify both wire results and exclusion
when the turn lacks the grant. Onboarding can keep the existing declaration
pending its own callable surface check.

Parent runs compilation and Iroh E2E. Follow the shared worker guide.
Keep edits to the existing `specify.propose` declaration with integration.
