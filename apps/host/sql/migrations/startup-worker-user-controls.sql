CREATE TABLE IF NOT EXISTS worker_user_pauses (
    attempt_id TEXT PRIMARY KEY REFERENCES worker_control(attempt_id)
);

CREATE TABLE IF NOT EXISTS worker_message_models (
    seq INTEGER PRIMARY KEY REFERENCES worker_chat_messages(seq),
    requested TEXT,
    selection TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS worker_operation_models (
    operation_id TEXT PRIMARY KEY REFERENCES worker_runs(operation_id),
    selection TEXT NOT NULL,
    previous TEXT NOT NULL,
    session_epoch TEXT REFERENCES worker_runs(operation_id)
);

CREATE TABLE IF NOT EXISTS worker_stop_boundaries (
    operation_id TEXT PRIMARY KEY REFERENCES worker_runs(operation_id),
    clean_oid TEXT NOT NULL CHECK(length(clean_oid) IN (40,64))
);

CREATE TABLE IF NOT EXISTS worker_leader_notices (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT,
    event_id TEXT NOT NULL UNIQUE,
    attempt_id TEXT NOT NULL REFERENCES worker_control(attempt_id),
    kind TEXT NOT NULL CHECK(kind IN ('worker_blocked','worker_help_requested')),
    state TEXT NOT NULL DEFAULT 'queued' CHECK(state IN ('queued','dispatching','handled','uncertain','unavailable')),
    UNIQUE(attempt_id,kind)
);
