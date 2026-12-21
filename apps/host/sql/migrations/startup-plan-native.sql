CREATE TABLE IF NOT EXISTS plan_native_checkpoints (
    request_id TEXT PRIMARY KEY REFERENCES plan_turns(request_id),
    checkpoint TEXT NOT NULL
) STRICT;

-- The public logical turn stays put. A fresh physical attempt is admitted only
-- by the supervisor and never by startup or a workspace discovery request.
CREATE TABLE IF NOT EXISTS captain_identity (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1), mission_id TEXT NOT NULL UNIQUE
) STRICT;
CREATE TABLE IF NOT EXISTS captain_attempts (
    logical_id TEXT PRIMARY KEY REFERENCES plan_turns(request_id),
    attempt_id TEXT NOT NULL UNIQUE,
    prior_proof TEXT, proof TEXT,
    registry_revision TEXT, inputs_revision TEXT, position TEXT, prior_state TEXT, delivery TEXT,
    checkpoint_revision TEXT, handoffs TEXT NOT NULL DEFAULT '[]',
    project_ids TEXT NOT NULL DEFAULT '[]'
) STRICT;
CREATE TABLE IF NOT EXISTS captain_session_position (
    request_id TEXT PRIMARY KEY REFERENCES plan_native_checkpoints(request_id) ON DELETE CASCADE,
    position TEXT NOT NULL, state TEXT NOT NULL
) STRICT;

-- Reservation is not a delivered receipt. A crash after an ambiguous offer must
-- not cause a different turn to send the same private handoff again.
CREATE TABLE IF NOT EXISTS captain_handoff_reservations (
    notification_id TEXT PRIMARY KEY, logical_id TEXT NOT NULL REFERENCES plan_turns(request_id)
) STRICT;
