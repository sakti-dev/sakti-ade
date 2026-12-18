CREATE TABLE IF NOT EXISTS project_onboarding (
    project_id TEXT PRIMARY KEY REFERENCES projects(project_id),
    document TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS onboarding_missions (
    sequence INTEGER PRIMARY KEY,
    mission_id TEXT NOT NULL UNIQUE,
    project_id TEXT NOT NULL UNIQUE REFERENCES projects(project_id)
);

-- Assign an identity to existing onboarding conversations before serving the Inbox.
INSERT INTO onboarding_missions(mission_id, project_id)
SELECT lower(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-4' ||
    substr(hex(randomblob(2)), 2) || '-8' || substr(hex(randomblob(2)), 2) || '-' ||
    hex(randomblob(6))), project_id
FROM project_onboarding AS saved
WHERE NOT EXISTS (SELECT 1 FROM onboarding_missions WHERE project_id = saved.project_id);
