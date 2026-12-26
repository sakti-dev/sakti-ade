# Exercise the whole Iroh flow

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/tests/multi_delivery.py` | Reuse fixtures, managed Worker and Merge expectations. |
| `apps/host-blood/tests/projects_parity.py` | Reuse Plan and Specify fake ACP examples and Iroh client. |
| `apps/host-blood/src/missions/approval/contract.blood` | Proposal and approval wire body fields. |

Own a new `apps/host-blood/tests/plan_to_delivery.py`. Register two
disposable Projects with approved check scripts in their base commits.
Submit Plan via Iroh, wait for a completed turn scoped to both Projects,
then propose and approve a Mission through the new routes. Submit the
Specify turn and have fake ACP read both Projects and call
`specify.propose` with two independent and one dependent deliverable,
plus the pinned-base script. Restart before confirming and refuse a
stale revision. Confirm and run the existing Build, Verify and Merge
routes through Done. Check replay and no extra work or receipts. Do not
write any Mission, Specify, approval, or Build product rows with SQL.
The integration owner runs the E2E after wiring.
