-- The immutable input seal belongs to one physical adapter operation. Checkpoint
-- progress becomes eligible only when this same turn has also committed completed.
CREATE TABLE IF NOT EXISTS leader_session_turns (
    turn_id TEXT PRIMARY KEY REFERENCES specify_turns(turn_id),
    seal TEXT NOT NULL CHECK(json_valid(seal)),
    checkpoint TEXT CHECK(checkpoint IS NULL OR json_valid(checkpoint)),
    position TEXT CHECK(position IS NULL OR json_valid(position)),
    continuity TEXT CHECK(continuity IS NULL OR json_valid(continuity)),
    witness TEXT CHECK(witness IS NULL OR json_valid(witness))
) STRICT;
CREATE TABLE IF NOT EXISTS leader_recovery_successors (
    prior TEXT PRIMARY KEY REFERENCES specify_turns(turn_id),
    successor TEXT NOT NULL UNIQUE REFERENCES specify_turns(turn_id)
) STRICT;
