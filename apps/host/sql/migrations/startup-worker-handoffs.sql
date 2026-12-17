CREATE TABLE IF NOT EXISTS worker_handoffs (
    attempt_id TEXT PRIMARY KEY REFERENCES lifecycle_worker_attempts(attempt_id),
    slice_json TEXT NOT NULL,
    specification_json TEXT NOT NULL,
    requirements_json TEXT NOT NULL
);
