CREATE TABLE build_admissions (
    build_id TEXT PRIMARY KEY NOT NULL REFERENCES build_authorizations(build_id),
    project_id TEXT NOT NULL,
    deliverable TEXT NOT NULL,
    base_commit TEXT NOT NULL CHECK (length(base_commit) IN (40,64))
);
CREATE TABLE work_slices (
    sequence INTEGER PRIMARY KEY,
    build_id TEXT NOT NULL UNIQUE REFERENCES build_authorizations(build_id),
    slice_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN
        ('queued','running','awaiting_integration','failed','interrupted')),
    attempt_id TEXT,
    error_code TEXT,
    diff_paths TEXT,
    diff_patch TEXT,
    created_ms INTEGER NOT NULL,
    updated_ms INTEGER NOT NULL,
    CHECK((state='queued') = (attempt_id IS NULL)),
    CHECK((state='awaiting_integration') = (diff_patch IS NOT NULL)),
    CHECK(state NOT IN ('failed','interrupted') OR error_code IS NOT NULL)
);
CREATE TABLE work_slice_attempts (
    attempt_id TEXT PRIMARY KEY,
    build_id TEXT NOT NULL REFERENCES work_slices(build_id),
    slice_id TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('active','finished','failed','interrupted')),
    started_ms INTEGER NOT NULL,
    ended_ms INTEGER,
    CHECK((state='active') = (ended_ms IS NULL))
);
create index work_slice_attempts_by_build
    ON work_slice_attempts(build_id);
