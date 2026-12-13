-- Frozen shared schema. Install once under Host migration 10 before private schemas.
CREATE TABLE lifecycle_state (
    build_id TEXT PRIMARY KEY REFERENCES build_authorizations(build_id),
    phase TEXT NOT NULL CHECK(phase IN ('build','verify','in_review','done')),
    round INTEGER NOT NULL CHECK(round BETWEEN 1 AND 4294967295),
    version INTEGER NOT NULL CHECK(version >= 1),
    review_id TEXT,
    resume_required INTEGER NOT NULL DEFAULT 0 CHECK(resume_required IN (0,1)),
    blocker TEXT
);

-- Only Worker execution writes these tables. Original reservations remain v8 authority
-- for preparing trees. Materialized execution rows retain every retry's identity.
CREATE TABLE lifecycle_worker_attempts (
    attempt_id TEXT PRIMARY KEY,
    build_id TEXT NOT NULL,
    slice_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    base_commit TEXT NOT NULL CHECK(length(base_commit) IN (40,64)),
    branch TEXT NOT NULL UNIQUE,
    path TEXT NOT NULL UNIQUE,
    directory_id TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN (
        'prepared','starting','running','waiting_permission','pausing','paused',
        'completed','failed','interrupted','cancelled','needs_attention'
    )),
    version INTEGER NOT NULL CHECK(version >= 1),
    permission_mode TEXT NOT NULL CHECK(permission_mode IN ('ask_for_approval','accept_edits','full_access')),
    error_code TEXT,
    UNIQUE(attempt_id,build_id,slice_id,project_id),
    FOREIGN KEY(build_id,project_id) REFERENCES build_members(build_id,project_id)
);
CREATE TABLE lifecycle_current_workers (
    build_id TEXT NOT NULL,
    slice_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL UNIQUE,
    PRIMARY KEY(build_id,slice_id),
    FOREIGN KEY(attempt_id,build_id,slice_id,project_id)
        REFERENCES lifecycle_worker_attempts(attempt_id,build_id,slice_id,project_id)
);
CREATE TABLE lifecycle_completed_attempts (
    attempt_id TEXT PRIMARY KEY REFERENCES lifecycle_worker_attempts(attempt_id),
    result_commit TEXT NOT NULL CHECK(length(result_commit) IN (40,64))
);

-- Only result integration writes receipts, one winner per slice.
CREATE TABLE lifecycle_integrations (
    build_id TEXT NOT NULL,
    slice_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL UNIQUE REFERENCES lifecycle_completed_attempts(attempt_id),
    previous_mission_commit TEXT NOT NULL CHECK(length(previous_mission_commit) IN (40,64)),
    mission_commit TEXT NOT NULL CHECK(length(mission_commit) IN (40,64)),
    PRIMARY KEY(build_id,slice_id),
    FOREIGN KEY(attempt_id,build_id,slice_id,project_id)
        REFERENCES lifecycle_worker_attempts(attempt_id,build_id,slice_id,project_id)
);

-- Integration writes intents; Verify and rework treat all rows as immutable.
CREATE TABLE lifecycle_leader_events (
    event_id TEXT PRIMARY KEY,
    build_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN ('integration_conflict','diff_unavailable')),
    source_id TEXT NOT NULL,
    UNIQUE(kind,source_id),
    FOREIGN KEY(build_id,project_id) REFERENCES build_members(build_id,project_id)
);

-- Verify writes each accepted supplemental graph once. The first round is the
-- existing slice_generations graph. This table always starts at round 2.
CREATE TABLE lifecycle_rework (
    build_id TEXT NOT NULL REFERENCES lifecycle_state(build_id),
    round INTEGER NOT NULL CHECK(round >= 2),
    graph_json TEXT NOT NULL,
    PRIMARY KEY(build_id,round)
);
CREATE TABLE lifecycle_reviews (
    review_id TEXT PRIMARY KEY,
    build_id TEXT NOT NULL REFERENCES lifecycle_state(build_id),
    round INTEGER NOT NULL CHECK(round >= 1),
    input_json TEXT NOT NULL,
    verdict_json TEXT
);

-- Merge is the sole writer; immutable confirmed successes across all operations.
CREATE TABLE lifecycle_merged_projects (
    build_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    review_id TEXT NOT NULL REFERENCES lifecycle_reviews(review_id),
    target_branch TEXT NOT NULL,
    reviewed_mission_commit TEXT NOT NULL CHECK(length(reviewed_mission_commit) IN (40,64)),
    merged_commit TEXT NOT NULL CHECK(length(merged_commit) IN (40,64)),
    PRIMARY KEY(build_id,project_id),
    FOREIGN KEY(build_id,project_id) REFERENCES build_members(build_id,project_id)
);
