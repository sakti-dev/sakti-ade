CREATE TABLE blood_lifecycle_resume_items (
    mission_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    build_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN ('worker','verify')),
    target_id TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    PRIMARY KEY(mission_id, request_id, kind, target_id)
);
CREATE TABLE blood_lifecycle_resumes (
    mission_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    build_id TEXT NOT NULL,
    completed INTEGER NOT NULL DEFAULT 0 CHECK(completed IN (0,1)),
    created_ms INTEGER NOT NULL,
    completed_ms INTEGER,
    PRIMARY KEY(mission_id, request_id)
);
CREATE TABLE blood_multi_adjustments (
    request_id TEXT PRIMARY KEY NOT NULL,
    mission_id TEXT NOT NULL,
    build_id TEXT NOT NULL,
    request_json TEXT NOT NULL,
    receipt_json TEXT NOT NULL,
    created_ms INTEGER NOT NULL
);
CREATE TABLE blood_multi_slice_retirements (
    build_id TEXT NOT NULL,
    slice_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    previous_state TEXT NOT NULL CHECK(previous_state IN ('queued','failed','interrupted')),
    attempt_id TEXT,
    title TEXT NOT NULL,
    requires_json TEXT NOT NULL,
    reference_ids_json TEXT NOT NULL,
    error_code TEXT,
    retired_ms INTEGER NOT NULL,
    PRIMARY KEY(build_id, slice_id)
);
create index blood_lifecycle_resumes_by_mission
    ON blood_lifecycle_resumes(mission_id, created_ms);
create index blood_multi_retirements_by_request
    ON blood_multi_slice_retirements(request_id);
