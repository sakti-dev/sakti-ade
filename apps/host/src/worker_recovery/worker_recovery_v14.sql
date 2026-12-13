-- Frozen recovery schema. Apply once at Host user_version 14.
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
