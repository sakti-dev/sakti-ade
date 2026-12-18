CREATE TABLE IF NOT EXISTS project_onboarding (
    project_id TEXT PRIMARY KEY REFERENCES projects(project_id),
    document TEXT NOT NULL
);
