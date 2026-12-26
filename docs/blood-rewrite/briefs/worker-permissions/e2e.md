# Permission acceptance

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/tests/plan_to_delivery.py --recovery` | Known two-Project public scenario and provider gates. |
| `apps/host-blood/src/workers/__test__/run_tests.blood` | Scripted Worker fixtures for controlled adapter. |
| `apps/host-blood/src/workers/permission_contract.blood` | PermissionView and decision bodies. |

Own only acceptance/test fixtures under `apps/host-blood/tests/`. Coordinate
with parent on a cross-module driver exposing a test-only confined Worker
layer through dependency injection. Use two disposable repositories,
fresh migrated SQLite, and fake ACP/Psychoscript. Write the test plan and
implement the portions the available entry points can actually exercise.
Do not seed a fake pending request and present it as provider-generated.
First assert the existing public Recovery gate for unsupported Vibe;
cover the exact protected effect using the controlled test adapter. Public
Iroh routes planned by the parent:
- GET /v1/missions/{id}/workers/{attempt}/permissions returns a list.
- POST /v1/missions/{id}/workers/{attempt}/permissions/{permission}
  accepts request_id and decision allow/deny (202 fresh, 200 replay).

Exercise read, allow, deny, restart expiration with retained draft,
stale answer after Retry, and fresh permission in the successor generation.
Complete delivery on supported paths without credentials. Document any
acceptance gaps explicitly, including the absence of a certified restricted
provider route. The coordinator runs the combined checks.
