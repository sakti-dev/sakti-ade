CREATE TABLE blood_build_agent_selections (
    build_id TEXT PRIMARY KEY NOT NULL REFERENCES blood_multi_builds(build_id),
    worker_selection TEXT NOT NULL CHECK(json_valid(worker_selection)),
    verify_selection TEXT NOT NULL CHECK(json_valid(verify_selection))
);
