-- Additional historical state for the v14 -> v15 case only.
BEGIN;
CREATE TABLE worker_recovery_notices (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  notice_id TEXT NOT NULL UNIQUE,
  attempt_id TEXT NOT NULL UNIQUE REFERENCES lifecycle_worker_attempts(attempt_id),
  worker_version INTEGER NOT NULL CHECK(worker_version >= 1),
  phase_version INTEGER NOT NULL CHECK(phase_version >= 1),
  error_code TEXT NOT NULL CHECK(error_code IN ('dirty_worktree','reply_too_large','protocol_error')),
  state TEXT NOT NULL CHECK(state IN ('queued','dispatching','ready','stale','unavailable')),
  advice_json TEXT,
  CHECK((state = 'ready') = (advice_json IS NOT NULL))
);
INSERT INTO worker_recovery_notices
    SELECT 3,'00000016-1111-4111-8111-111111111111',attempt_id,7,2,'protocol_error','stale',NULL
    FROM worker_control;
PRAGMA user_version=14;
COMMIT;
