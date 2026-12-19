CREATE TABLE IF NOT EXISTS agent_model_preferences (
    agent_id TEXT PRIMARY KEY,
    document TEXT NOT NULL CHECK (json_valid(document))
) STRICT;
