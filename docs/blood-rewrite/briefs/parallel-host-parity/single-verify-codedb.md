# Single-Project Verify CodeDB

Read `AGENTS.md` and the shared briefs guidance. Own the single-Project
reviewer and focused tests. Parent owns composition in `delivery_runtime`
and headless Iroh. Coordinate any shared helper changes before testing.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/verify/review.blood` | Start from `single_review_pin`. Add a managed reviewer layer using the exact combined candidate. |
| `apps/host-blood/src/missions/integration/run.blood` | `prepare_review` owns the review candidate and target. Do not derive a grant from a current branch or provider text. |
| `apps/host-blood/src/missions/verify/codedb_access.blood` | Reuse the read-only Verify grant and per-script runtime. |
| `apps/host-blood/src/missions/verify/multi_verify.blood` | Reuse the bounded ACP Verify turn mechanics where possible. |
| `apps/host/src/missions/verify/` | Confirm the Rust reviewer tools and pin behavior. |

Provide CodeDB only from a valid Host-issued candidate and Project. Keep the
existing tool-free behavior when the scanner is unavailable. Preserve reply
limits, close on every terminal path, and use the exact reviewer request
identity. Test absent pins, wrong Project, and the approved snapshot selected
when HEAD moves. No translator applies to capability and ACP wiring. Report
the production layer and required capabilities for the parent.
