ALTER TABLE blood_delivery_results ADD COLUMN review_id TEXT;
ALTER TABLE blood_delivery_results ADD COLUMN target_branch TEXT;
ALTER TABLE blood_delivery_results ADD COLUMN target_commit TEXT;

CREATE TABLE blood_merge_operations (
    request_id TEXT PRIMARY KEY NOT NULL,
    build_id TEXT NOT NULL REFERENCES blood_delivery_results(build_id),
    review_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    target_branch TEXT NOT NULL,
    target_commit TEXT NOT NULL CHECK(length(target_commit) IN (40,64)),
    mission_commit TEXT NOT NULL CHECK(length(mission_commit) IN (40,64)),
    phase TEXT NOT NULL CHECK(phase IN ('queued','done','stale','blocked')),
    merged_commit TEXT CHECK(merged_commit = mission_commit),
    error_code TEXT,
    CHECK((phase='done') = (merged_commit IS NOT NULL)),
    CHECK((phase IN ('stale','blocked')) = (error_code IS NOT NULL))
);

CREATE UNIQUE INDEX blood_merge_active
    ON blood_merge_operations(build_id) WHERE phase IN ('queued','done');
