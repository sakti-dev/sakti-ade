CREATE TABLE blood_project_workflow_approvals (
    project_id TEXT PRIMARY KEY NOT NULL CHECK(length(project_id) = 36),
    approval_key TEXT NOT NULL CHECK(length(approval_key) BETWEEN 1 AND 512),
    legacy INTEGER NOT NULL DEFAULT 0 CHECK(legacy IN (0, 1))
) STRICT;
CREATE TABLE blood_project_workflow_items (
    project_id TEXT NOT NULL CHECK(length(project_id) = 36),
    role TEXT NOT NULL CHECK(role IN ('plan','specify','worker','verify')),
    position INTEGER NOT NULL CHECK(position >= 0),
    skill_id TEXT NOT NULL CHECK(length(skill_id) = 36),
    revision INTEGER NOT NULL CHECK(revision >= 1),
    name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 128),
    PRIMARY KEY (project_id, role, position),
    UNIQUE (project_id, role, skill_id),
    FOREIGN KEY (project_id) REFERENCES blood_project_workflow_approvals(project_id),
    FOREIGN KEY (skill_id, revision) REFERENCES blood_skill_versions(skill_id, revision)
) STRICT;
