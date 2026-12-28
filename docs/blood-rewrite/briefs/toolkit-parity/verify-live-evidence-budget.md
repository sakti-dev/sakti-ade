# Verify evidence budget over Iroh

Use the existing fake ACP Verify turn in
`apps/host-blood/tests/plan_to_delivery.py --toolkits`. The parent will
build the Host and run E2E. Own only the Python fixture and do not run a
build. Read the Toolkit-first checklist in MAP.md.

Extend the live turn with a disposable Git change large enough to exercise
the shared 48 KiB budget in
`apps/host-blood/src/missions/verify/evidence_runtime.blood`. Across separate
Code Mode scripts in the same turn, verify an accepted pinned diff, an
over-budget refusal, and that the refusal did not debit the remaining
budget. Keep the existing verdict prerequisite and completion assertions.
Use bounded call counts and make the case deterministic without CodeDB.
If the fixture exposes a runtime bug, report it and leave Blood source
changes to the parent. This is Python fixture work, so no translator.
