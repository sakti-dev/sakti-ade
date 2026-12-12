-- Install with the shared lifecycle schema, once, under the Host process lock.
CREATE TABLE verify_inputs (
    review_id TEXT PRIMARY KEY REFERENCES lifecycle_reviews(review_id),
    seal TEXT NOT NULL CHECK(length(seal)=64)
);
CREATE TABLE verify_runs (
    seq INTEGER PRIMARY KEY,
    run_id TEXT NOT NULL UNIQUE,
    review_id TEXT NOT NULL REFERENCES verify_inputs(review_id),
    kind TEXT NOT NULL CHECK(kind IN ('review','leader')),
    direction TEXT CHECK(length(CAST(direction AS BLOB)) BETWEEN 1 AND 8192),
    state TEXT NOT NULL CHECK(state IN
      ('queued','running','interrupted','failed','passed','findings','accepted')),
    partial_text TEXT NOT NULL DEFAULT '' CHECK(length(CAST(partial_text AS BLOB))<=32768),
    error_code TEXT,
    dispatch TEXT CHECK(dispatch IN ('not_dispatched','dispatched')),
    CHECK((state IN ('failed','interrupted'))=(error_code IS NOT NULL))
);
CREATE UNIQUE INDEX verify_one_live ON verify_runs(review_id)
    WHERE state IN ('queued','running');
CREATE INDEX verify_history ON verify_runs(review_id,seq);
CREATE TABLE verify_requests (
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    request_id TEXT NOT NULL,
    payload TEXT NOT NULL,
    PRIMARY KEY(mission_id,request_id)
);
CREATE TABLE verify_windows (
    build_id TEXT PRIMARY KEY REFERENCES lifecycle_state(build_id),
    start_round INTEGER NOT NULL,
    allowance INTEGER NOT NULL CHECK(allowance=3),
    direction TEXT NOT NULL,
    request_id TEXT NOT NULL
);
CREATE TABLE verify_rounds (
    build_id TEXT NOT NULL,
    round INTEGER NOT NULL,
    run_id TEXT NOT NULL UNIQUE REFERENCES verify_runs(run_id),
    findings TEXT NOT NULL,
    objectives TEXT NOT NULL,
    PRIMARY KEY(build_id,round),
    FOREIGN KEY(build_id,round) REFERENCES lifecycle_rework(build_id,round)
);
CREATE TABLE verify_waiting (
    build_id TEXT PRIMARY KEY REFERENCES lifecycle_state(build_id),
    error_code TEXT NOT NULL,
    project_id TEXT
);
