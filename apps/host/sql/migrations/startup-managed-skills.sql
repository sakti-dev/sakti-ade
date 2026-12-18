CREATE TABLE IF NOT EXISTS managed_skills (
    id TEXT PRIMARY KEY NOT NULL,
    source TEXT NOT NULL,
    slug TEXT NOT NULL,
    name TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
    UNIQUE (source, slug)
);

CREATE TABLE IF NOT EXISTS local_skill_enablement (
    id TEXT PRIMARY KEY NOT NULL
);
