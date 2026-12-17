-- The human-facing run never changes. An internal execution is a genuine
-- verify_runs attempt so the ordinary lease, journal and boot barrier apply.
CREATE TABLE IF NOT EXISTS verify_chat_messages (
    ordinal INTEGER PRIMARY KEY,
    run_id TEXT NOT NULL REFERENCES verify_runs(run_id),
    sequence INTEGER NOT NULL CHECK(sequence>0),
    request_id TEXT NOT NULL UNIQUE,
    text TEXT NOT NULL CHECK(length(CAST(text AS BLOB)) BETWEEN 1 AND 8192),
    seal TEXT NOT NULL CHECK(length(seal)=64),
    selection_json TEXT NOT NULL CHECK(json_valid(selection_json)),
    UNIQUE(run_id,sequence)
);
CREATE TABLE IF NOT EXISTS verify_chat_attempts (
    id INTEGER PRIMARY KEY,
    run_id TEXT NOT NULL UNIQUE REFERENCES verify_runs(run_id),
    root_run_id TEXT NOT NULL REFERENCES verify_runs(run_id),
    ordinal INTEGER NOT NULL REFERENCES verify_chat_messages(ordinal),
    prior_json TEXT NOT NULL CHECK(json_valid(prior_json)
        AND length(CAST(prior_json AS BLOB)) BETWEEN 1 AND 32768),
    CHECK(run_id<>root_run_id)
);
CREATE INDEX IF NOT EXISTS verify_chat_history ON verify_chat_attempts(ordinal,id);
