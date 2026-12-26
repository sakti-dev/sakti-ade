# Public Iroh acceptance

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/tests/plan_to_delivery.py` | Add an opt-in recovery scenario alongside the baseline public setup. |
| `apps/host-blood/tests/projects_parity.py` | Reuse the Iroh process and disposable checkout fixtures. |
| `apps/host-blood/src/missions/delivery/recovery_contract.blood` | Wire request field names. |

Own only the acceptance Python and fake ACP fixtures. Use two disposable
repositories, fresh migrated SQLite, fake ACP, and separate host and Iroh
client processes. Prepare public Plan → Mission → Specify → Build as the
baseline already does. Add bounded gates in the fake ACP for deterministic
pause or interruption. Assert a retained attempt after resume, a fresh ID
after retry, and a stable blocked outcome for a restricted mode. Exercise a
changes-requested review, append a repair slice, get a fresh passing review
ID and approve Merge to Done. Keep the ordinary baseline working. Start
with the existing script and fixture as the starter. No typed Rust input
applies to this lane.

New Iroh requests (body enclosed as with other routes):
- POST /v1/missions/{id}/workers/{attempt}/{pause|resume|cancel|retry}
  with request_id.
- PUT /v1/missions/{id}/workers/permission-mode with request_id and
  permission_mode (ask_for_approval, accept_edits or full_access).
- POST /v1/missions/{id}/verify/repair with request_id, review_id and
  slices (Specify deliverables with empty reference_ids).
- GET work-slices shows state, attempt_id and error_code.
- Fresh commands return 202. Exact replay returns 200.

The coordinator runs shared runtime verification. Provide scenario
commands, open expectations and a short report on fixture reuse.
