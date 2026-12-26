# Worker permission acceptance plan

Fixtures are disposable: two real temporary Git checkouts, a fresh migrated
SQLite database, and fake ACP/Psychoscript only. No accounts, credentials, or
real Host data are used.

## Public Recovery gate

Covered in `plan_to_delivery.py --recovery` (two Projects, fresh migrated
store, fake ACP):

1. `PUT /v1/missions/{id}/workers/permission-mode` accepts
   `ask_for_approval` and `accept_edits` as fresh `202`, exact replay `200`,
   and rejects the same request ID with a different mode as
   `409 idempotency_conflict`.
2. Under `ask_for_approval`, each initial Worker slice fails before ACP with
   `unsupported_permission_mode`; retries under `accept_edits` fail the same
   way and no worker prompt is logged.
3. `GET /v1/missions/{id}/workers/{attempt}/permissions` returns `[]` for
   each blocked attempt. Posting an answer for a nonexistent permission
   returns `409 stale_state`.
4. Switching to `full_access` lets explicit Retry start real fake-ACP Worker
   turns, pause/cancel/resume/retry, repair, fresh review, and Merge to Done.

## Controlled confined Worker adapter

Covered by `worker_permissions_acceptance_tests.blood`, which injects the
real SQLite permission store behind `PermissionGate`, the real guarded
`invoke_guarded` dispatcher, the real `WorkerAccess` and `Files.Host` stack,
and a real attempt worktree directory. The scripted adapter is test-only; it
writes no files except through guarded workspace tools.

Cases:

- Read is allowed without a permission row.
- A guarded write opens a pending record and leaves the worktree unchanged.
- The same wire handler used by Iroh lists the real pending request
  without its arguments, accepts Deny once, and returns an exact replay.
  The denied call never invokes Files.
- Allow is consumed exactly once; the exact action reaches disk and a replay
  is refused as `permission_consumed`. The wire handler returns `202` for
  the first answer and `200` for its exact replay.
- The same permission ID with different arguments cannot write.
- Unknown tool names (`bash`) stay `policy_unsupported` even in FullAccess.
- Host restart projects pending consent to `expired`, rejects the stale
  answer, leaves the retained draft intact, and never executes the write.
- Resume on the same attempt creates a new generation: old-generation consent
  stays unusable and a fresh permission is required.
  The old generation also cannot read from the retained worktree.
- Retry retires the old attempt: a still-pending old permission cannot be
  answered or consumed, and the successor attempt needs its own fresh
  permission.

## Acceptance gaps

- There is no certified restricted provider route. Production Vibe fails
  closed before launch under `ask_for_approval`/`accept_edits`, so a pending
  permission cannot be provider-generated through the public Host process.
- Consequently the public Iroh `POST .../permissions/{permission}` allow/deny
  lifecycle, restart expiration, stale answer after Retry, and successor
  generation are not exercised over the public routes. Those are exercised
  through the controlled adapter above against the real store, shared wire
  handler, and filesystem.
- Seeding a pending row and calling it provider-generated is explicitly not
  done. If a public-route lifecycle check is required later, it needs a
  test-only confined Worker layer injected through the transport dependency
  path, not an SQLite fixture.

## Checks run

- `nix develop -c bash -euc 'cd apps/host-blood && blood test tests/worker_permissions_acceptance_tests.blood'` — 2 passed.
- `nix develop -c env PYTHONDONTWRITEBYTECODE=1 python3 apps/host-blood/tests/plan_to_delivery.py --recovery target/debug/sakti-host target/debug/sakti-iroh-spike apps/host-blood/target/libhost_blood.so` — passed after rebuilding the shared library.
- `nix develop -c python3 -m py_compile apps/host-blood/tests/plan_to_delivery.py` — passed.
