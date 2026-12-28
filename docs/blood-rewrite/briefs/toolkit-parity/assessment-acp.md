# Assessment ACP execution

The journal can reserve an attempt and distinguish a fresh provider claim
from a retry. A bound submission records one validated result. Build the
provider loop that connects those two pieces under the existing Vibe ACP
bridge. Use `assessment_turn_grant` in
`apps/host-blood/src/toolkits/codemode/assessment_grant.blood` as the
in-place starter. The only grant is the submission tool for the exact
owner and attempt. Compare the Rust evaluator in
`apps/host/src/toolkits/codemode/assessment/journal.rs`.

Own the grant, assessment ACP runner, and adjacent tests. Use the normal
provider-driven request/reply pattern from Onboarding or Specify.
Return a typed provider outcome for the separate settlement lane. Avoid
assuming that ordinary ACP errors prove pre-offer. Use a disposable
fake provider to check acceptance, rejection, cancelled or stale turns,
and process cleanup. Do not wire production Worker or Merge owners in
this lane. Parent runs compilation and end-to-end integration. No commit.
