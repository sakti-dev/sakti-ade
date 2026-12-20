-- Explicit Build Leader takeover of a stopped/failed Worker slice attempt.
-- The prior Worker attempt version is fenced; Leader finishes the existing slice
-- branch and completes through the normal Host integration and Verify pipeline.
CREATE TABLE IF NOT EXISTS work_slice_takeovers (
    build_id TEXT NOT NULL,
    slice_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL UNIQUE,
    prior_version INTEGER NOT NULL CHECK(prior_version >= 1),
    fenced_version INTEGER NOT NULL CHECK(fenced_version > prior_version),
    owner_kind TEXT NOT NULL DEFAULT 'leader' CHECK(owner_kind = 'leader'),
    reason TEXT NOT NULL CHECK(length(trim(reason)) > 0 AND length(CAST(reason AS BLOB)) <= 1024),
    state TEXT NOT NULL DEFAULT 'active' CHECK(state IN ('active', 'completed', 'cancelled')),
    summary TEXT CHECK(summary IS NULL OR (length(trim(summary)) > 0 AND length(CAST(summary AS BLOB)) <= 4096)),
    checks_json TEXT CHECK(checks_json IS NULL OR length(CAST(checks_json AS BLOB)) <= 16384),
    result_commit TEXT CHECK(result_commit IS NULL OR length(result_commit) IN (40, 64)),
    PRIMARY KEY(build_id, slice_id),
    FOREIGN KEY(attempt_id, build_id, slice_id, project_id)
        REFERENCES lifecycle_worker_attempts(attempt_id, build_id, slice_id, project_id)
);
