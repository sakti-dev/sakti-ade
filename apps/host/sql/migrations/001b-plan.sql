CREATE TABLE projects (
    project_id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    root_path TEXT NOT NULL,
    common_dir TEXT UNIQUE NOT NULL
);
CREATE TABLE plan_turns (
    sequence INTEGER PRIMARY KEY,
    request_id TEXT NOT NULL UNIQUE,
    status TEXT NOT NULL,
    user_text TEXT NOT NULL,
    assistant_text TEXT NOT NULL DEFAULT '',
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
    )
);
CREATE TABLE plan_turn_projects (
    request_id TEXT NOT NULL REFERENCES plan_turns(request_id),
    project_id TEXT NOT NULL REFERENCES projects(project_id),
    name TEXT NOT NULL,
    commit_id TEXT,
    PRIMARY KEY(request_id, project_id)
);
