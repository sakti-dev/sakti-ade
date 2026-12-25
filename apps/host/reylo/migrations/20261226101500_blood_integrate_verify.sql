CREATE TABLE blood_delivery_results (
    build_id TEXT PRIMARY KEY NOT NULL REFERENCES work_slices(build_id),
    attempt_id TEXT NOT NULL REFERENCES work_slice_attempts(attempt_id),
    revision INTEGER NOT NULL CHECK(revision > 0),
    phase TEXT NOT NULL CHECK(phase IN
        ('integrating','integration_blocked','verifying','verify_blocked','changes_requested','in_review')),
    mission_commit TEXT CHECK(length(mission_commit) IN (40,64)),
    result TEXT,
    CHECK((mission_commit IS NULL) = (phase IN ('integrating','integration_blocked'))),
    CHECK((result IS NULL) = (phase IN ('integrating','verifying')))
);
