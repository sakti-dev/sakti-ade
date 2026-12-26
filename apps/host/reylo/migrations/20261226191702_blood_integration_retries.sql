CREATE TABLE blood_integration_retries (
    mission_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    build_id TEXT NOT NULL,
    slice_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    layout TEXT NOT NULL CHECK(layout IN ('multi','single')),
    expected_tip TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    PRIMARY KEY(mission_id, request_id)
);
