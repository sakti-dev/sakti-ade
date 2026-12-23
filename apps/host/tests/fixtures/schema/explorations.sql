CREATE TABLE explorations (
    exploration_id TEXT PRIMARY KEY NOT NULL,
    request_id TEXT NOT NULL UNIQUE REFERENCES plan_turns(request_id),
    status TEXT NOT NULL,
    findings_text TEXT NOT NULL DEFAULT '',
    error_code TEXT,
    error_project_id TEXT REFERENCES projects(project_id),
    CHECK (
      (status IN ('running','completed') AND error_code IS NULL AND error_project_id IS NULL)
      OR (status = 'interrupted' AND error_code IS NOT NULL
          AND error_code = 'host_interrupted' AND error_project_id IS NULL)
      OR (status = 'failed' AND error_code IS NOT NULL AND (
           (error_code = 'project_unavailable' AND error_project_id IS NOT NULL)
           OR (error_project_id IS NULL AND error_code IN (
               'harness_unavailable','harness_auth_required','harness_failed',
               'harness_timeout','reply_too_large'))))
    ),
    -- During migration a failed record can precede its members, never its commit.
    FOREIGN KEY (exploration_id, error_project_id)
        REFERENCES exploration_projects(exploration_id, project_id) DEFERRABLE INITIALLY DEFERRED
);
CREATE TABLE exploration_projects (
    exploration_id TEXT NOT NULL REFERENCES explorations(exploration_id),
    project_id TEXT NOT NULL REFERENCES projects(project_id),
    name TEXT NOT NULL,
    commit_id TEXT,
    PRIMARY KEY(exploration_id, project_id)
);
