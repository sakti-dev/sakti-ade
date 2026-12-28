# Assessment runtime composition

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/transport/assessment_runtime.blood` | In-place `persist_assessment_provider_outcome` draft. Keep claim-only settlement. |
| `src/toolkits/codemode/assessment_acp.blood` and `assessment_settlement.blood` under `apps/host-blood` | Use the existing runner, bounded result dispatcher, cancellation and exact settlement contracts. |
| `apps/host-blood/src/workers/assessment_owner.blood` and `apps/host-blood/src/missions/merge_assessment_owner.blood` | Compose existing authorization and publication layers by `AssessmentBinding.kind`. |
| `apps/host/src/toolkits/codemode/assessment/journal.rs` | Compare owner selection, private cwd, pin checks and result propagation. |

Own the new transport runtime and its adjacent tests. Build a Host-callable
function for an owner-issued, already-reserved attempt. Bind the real ACP
adapter to its private cwd and give it only the matching submission tool.
Select the matching Worker or Merge owner and publisher. For Merge, check
readonly checkout pins outside the writer transaction before dispatch and
again before allowing publication. Recheck cancellation around the pin
checks. Reuse existing isolated directory validation if applicable.

Use the draft to settle only a claimed run. Check replay without a second
launch, stale authority, and the exact terminal result of a fake ACP turn.
Keep Iroh routes, producer journals, and native Pi launch outside this lane.
This is capability and lifecycle wiring, so the starter was drafted by hand.
Parent owns compilation, integration, E2E and commit. Report the caller
signature and scope of the focused tests.
