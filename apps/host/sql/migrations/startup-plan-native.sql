CREATE TABLE IF NOT EXISTS plan_native_checkpoints (
    request_id TEXT PRIMARY KEY REFERENCES plan_turns(request_id),
    checkpoint TEXT NOT NULL
) STRICT;
