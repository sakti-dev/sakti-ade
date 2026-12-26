CREATE TABLE IF NOT EXISTS blood_multi_builds (
    sequence INTEGER PRIMARY KEY,
    build_id TEXT NOT NULL UNIQUE,
    mission_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    request_id TEXT NOT NULL UNIQUE,
    graph_json TEXT NOT NULL,
    created_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS blood_multi_pins (
    build_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL,
    project_id TEXT NOT NULL,
    target_branch TEXT NOT NULL,
    base_commit TEXT NOT NULL,
    tip_commit TEXT NOT NULL,
    PRIMARY KEY(build_id, project_id),
    UNIQUE(build_id, ordinal)
);
CREATE TABLE IF NOT EXISTS blood_multi_slices (
    build_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL,
    slice_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    title TEXT NOT NULL,
    requires_json TEXT NOT NULL,
    reference_ids_json TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN
        ('queued','running','awaiting_integration','integrated','failed','interrupted')),
    attempt_id TEXT,
    base_commit TEXT,
    error_code TEXT,
    diff_paths TEXT,
    diff_patch TEXT,
    created_ms INTEGER NOT NULL,
    updated_ms INTEGER NOT NULL,
    PRIMARY KEY(build_id, slice_id),
    UNIQUE(build_id, ordinal)
);
CREATE TABLE IF NOT EXISTS blood_multi_attempts (
    attempt_id TEXT PRIMARY KEY,
    build_id TEXT NOT NULL,
    slice_id TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('active','finished','failed','interrupted')),
    started_ms INTEGER NOT NULL,
    ended_ms INTEGER,
    CHECK((state='active') = (ended_ms IS NULL))
);
CREATE TABLE IF NOT EXISTS blood_multi_integrations (
    build_id TEXT NOT NULL,
    slice_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    previous_tip TEXT NOT NULL,
    commit_oid TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    PRIMARY KEY(build_id, slice_id)
);
CREATE INDEX IF NOT EXISTS blood_multi_slices_by_state
    ON blood_multi_slices(state);
CREATE INDEX IF NOT EXISTS blood_multi_attempts_by_build
    ON blood_multi_attempts(build_id);

CREATE TABLE IF NOT EXISTS blood_multi_merge_operations (
    request_id TEXT PRIMARY KEY NOT NULL,
    mission_id TEXT NOT NULL,
    build_id TEXT NOT NULL,
    review_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    phase TEXT NOT NULL CHECK(phase IN ('queued','running','done','blocked','stale')),
    pins_json TEXT NOT NULL,
    merged_json TEXT NOT NULL,
    blocked_project TEXT,
    error_code TEXT,
    created_ms INTEGER NOT NULL,
    updated_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS blood_multi_merge_receipts (
    build_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    review_id TEXT NOT NULL,
    target_branch TEXT NOT NULL,
    target_commit TEXT NOT NULL,
    mission_commit TEXT NOT NULL,
    merged_commit TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    PRIMARY KEY(build_id, project_id)
);

CREATE TABLE blood_multi_reviews (
    build_id TEXT PRIMARY KEY NOT NULL REFERENCES blood_multi_builds(build_id),
    phase TEXT NOT NULL CHECK(phase IN ('verifying','in_review','verify_blocked','changes_requested','retry')),
    review_json TEXT
);
