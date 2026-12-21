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

-- Provider journal only. A verdict still belongs to verify_runs/lifecycle_reviews.
-- Private provider checkpoint material; never project it in the public API.
CREATE TABLE IF NOT EXISTS verify_native_attempts (
    run_id TEXT PRIMARY KEY REFERENCES verify_runs(run_id),
    review_id TEXT NOT NULL REFERENCES verify_inputs(review_id),
    seal TEXT NOT NULL, selection TEXT NOT NULL, prompt_revision TEXT NOT NULL CHECK(length(prompt_revision)=64),
    position TEXT NOT NULL CHECK(json_valid(position)),
    boundary TEXT REFERENCES verify_runs(run_id),
    check_json TEXT CHECK(check_json IS NULL OR json_valid(check_json)),
    witness TEXT CHECK(witness IS NULL OR json_valid(witness)),
    checkpoint TEXT CHECK(checkpoint IS NULL OR json_valid(checkpoint)),
    continuity TEXT CHECK(continuity IS NULL OR json_valid(continuity)),
    CHECK (witness IS NULL OR checkpoint IS NULL),
    CHECK ((checkpoint IS NULL) = (continuity IS NULL))
) STRICT;
CREATE TABLE IF NOT EXISTS verify_native_successors (
    prior TEXT PRIMARY KEY REFERENCES verify_runs(run_id),
    successor TEXT NOT NULL UNIQUE REFERENCES verify_runs(run_id),
    root_run_id TEXT NOT NULL REFERENCES verify_runs(run_id)
) STRICT;
