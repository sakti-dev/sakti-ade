-- Additive Host data. No approved specification or Merge authority is writable here.
CREATE TABLE IF NOT EXISTS leader_adjustment_messages (
    turn_id TEXT PRIMARY KEY REFERENCES specify_turns(turn_id),
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    conversation_id TEXT NOT NULL,
    request_id TEXT NOT NULL UNIQUE REFERENCES specify_operations(request_id),
    build_id TEXT NOT NULL REFERENCES lifecycle_state(build_id),
    revision INTEGER NOT NULL,
    phase TEXT NOT NULL CHECK(phase IN ('build','verify','in_review')),
    round INTEGER NOT NULL,
    version INTEGER NOT NULL,
    review_id TEXT
);
CREATE TABLE IF NOT EXISTS leader_adjustments (
    turn_id TEXT PRIMARY KEY REFERENCES leader_adjustment_messages(turn_id),
    build_id TEXT NOT NULL REFERENCES lifecycle_state(build_id),
    arguments TEXT NOT NULL CHECK(json_valid(arguments) AND length(CAST(arguments AS BLOB))<=32768),
    bindings TEXT NOT NULL CHECK(json_valid(bindings)),
    expected_version INTEGER NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('holding','applied','approval_required','stale')),
    published_round INTEGER,
    CHECK((state='applied') = (published_round IS NOT NULL))
);
CREATE UNIQUE INDEX IF NOT EXISTS leader_adjustment_one_hold ON leader_adjustments(build_id)
    WHERE state IN ('holding','approval_required','stale');
CREATE TABLE IF NOT EXISTS leader_adjustment_fences (
    turn_id TEXT NOT NULL REFERENCES leader_adjustments(turn_id),
    slice_id TEXT NOT NULL,
    PRIMARY KEY(turn_id,slice_id)
);
