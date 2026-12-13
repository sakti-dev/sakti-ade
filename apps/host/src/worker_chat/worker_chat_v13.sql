-- Frozen cross-task schema. Apply once at Host user_version 13.
CREATE TABLE worker_chat_attempts (
  attempt_id TEXT PRIMARY KEY NOT NULL REFERENCES lifecycle_worker_attempts(attempt_id),
  state TEXT NOT NULL CHECK(state IN ('open','closing','closed')),
  clean_oid TEXT CHECK(clean_oid IS NULL OR length(clean_oid) IN (40,64))
);
CREATE TABLE worker_chat_messages (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  attempt_id TEXT NOT NULL REFERENCES worker_chat_attempts(attempt_id),
  request_id TEXT NOT NULL,
  text TEXT NOT NULL CHECK(length(CAST(text AS BLOB)) BETWEEN 1 AND 8192),
  status TEXT NOT NULL CHECK(status IN ('queued','dispatching','replied','undelivered','uncertain','failed')),
  operation_id TEXT UNIQUE REFERENCES worker_runs(operation_id),
  UNIQUE(attempt_id,request_id),
  CHECK(status != 'queued' OR operation_id IS NULL),
  CHECK(status NOT IN ('dispatching','replied','uncertain','failed') OR operation_id IS NOT NULL)
);
CREATE INDEX worker_chat_messages_by_attempt ON worker_chat_messages(attempt_id,seq);
CREATE TABLE worker_chat_finish_requests (
  attempt_id TEXT NOT NULL REFERENCES worker_chat_attempts(attempt_id),
  request_id TEXT NOT NULL,
  PRIMARY KEY(attempt_id,request_id)
);
