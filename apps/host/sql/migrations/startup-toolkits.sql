-- Additive, idempotent feature migration under the Host lock, like startup-preparations.
-- No version bump or history backfill. These are decisions to REVIEW, never authorizations.
CREATE TABLE IF NOT EXISTS toolkit_plan_decisions (
    request_id TEXT PRIMARY KEY NOT NULL REFERENCES plan_turns(request_id),
    proposal TEXT NOT NULL CHECK(length(CAST(proposal AS BLOB)) BETWEEN 1 AND 65536)
);
CREATE TABLE IF NOT EXISTS toolkit_build_requests (
    mission_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    turn_id TEXT UNIQUE NOT NULL REFERENCES specify_turns(turn_id),
    PRIMARY KEY(mission_id, revision),
    FOREIGN KEY(mission_id, revision) REFERENCES specify_revisions(mission_id, revision)
);
