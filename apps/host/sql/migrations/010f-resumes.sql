CREATE TABLE mission_resumes (
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    request_id TEXT NOT NULL,
    build_id TEXT NOT NULL REFERENCES build_authorizations(build_id),
    completed INTEGER NOT NULL DEFAULT 0 CHECK(completed IN (0,1)),
    PRIMARY KEY(mission_id,request_id)
);
