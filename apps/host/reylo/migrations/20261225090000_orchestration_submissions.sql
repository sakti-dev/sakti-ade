CREATE TABLE orchestration_submissions(
 mission_id TEXT NOT NULL,
 submission_id TEXT NOT NULL,
 revision INTEGER NOT NULL,
 payload TEXT NOT NULL CHECK(length(CAST(payload AS BLOB)) <= 131072),
 PRIMARY KEY(mission_id, submission_id, revision),
 FOREIGN KEY(mission_id, revision) REFERENCES specify_revisions(mission_id, revision)
);

CREATE TABLE orchestration_approvals(
 mission_id TEXT PRIMARY KEY NOT NULL,
 submission_id TEXT NOT NULL,
 revision INTEGER NOT NULL,
 mode TEXT NOT NULL CHECK(mode IN ('seq','dag','max')),
 request_id TEXT NOT NULL UNIQUE,
 FOREIGN KEY(mission_id, submission_id, revision)
   REFERENCES orchestration_submissions(mission_id, submission_id, revision)
);

CREATE TABLE orchestration_handoffs(
 build_id TEXT NOT NULL REFERENCES build_authorizations(build_id),
 step_id TEXT NOT NULL,
 payload TEXT NOT NULL,
 PRIMARY KEY(build_id, step_id)
);

CREATE TABLE orchestration_todos(
 build_id TEXT NOT NULL,
 step_id TEXT NOT NULL,
 items TEXT NOT NULL,
 PRIMARY KEY(build_id, step_id),
 FOREIGN KEY(build_id, step_id) REFERENCES orchestration_handoffs(build_id, step_id)
);

