# Pinned supporting files

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/skills/workflow.blood` | Approved pins keyed by Project, role, ID and exact revision. |
| `apps/host-blood/src/skills/{role_glue,install,delivery,fs_services}.blood` | Reuse existing exact reads, validated relative paths and bounded result DTOs. |
| `apps/host-blood/src/skills/__test__/workflow_tests.blood` | Existing two-Project and immutable-revision fixtures. |

Own Skills and focused tests. Parent wires Plan, Specify, Worker and
Onboarding call sites. Add a narrow read function with db, bound
Projects, role, identity, and optional relative path. Required reads use
the frozen revision. Keep optional discovery for unrelated skills.
If an existing name maps to multiple relevant pins, preserve an exact
unambiguous Project selector or return ambiguity. Never silently load
newest content for an applicable pin. Return explicit errors for missing
frozen files, foreign Project or role, and bad paths. Keep existing ID
caller payloads and optional legacy name calls working. Verify same skill
with two Projects and different pinned revisions, updates to the registry,
host restart, traversal refusal, and independence of optional discovery.
Use the compiling existing reader rather than translating its SQLite IO.
