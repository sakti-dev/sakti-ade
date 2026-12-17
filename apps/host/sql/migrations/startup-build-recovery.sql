CREATE TABLE IF NOT EXISTS leader_build_recovery (
    turn_id TEXT PRIMARY KEY REFERENCES specify_turns(turn_id),
    build_id TEXT NOT NULL REFERENCES build_authorizations(build_id),
    operation_count INTEGER NOT NULL
);
