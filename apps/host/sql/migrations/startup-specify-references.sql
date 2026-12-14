CREATE TABLE IF NOT EXISTS specify_revision_references (
    mission_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    ordinal INTEGER NOT NULL CHECK (ordinal BETWEEN 0 AND 7),
    reference_id TEXT NOT NULL,
    metadata_json TEXT NOT NULL,
    content TEXT NOT NULL,
    sha256 TEXT NOT NULL CHECK (length(sha256) = 64),
    PRIMARY KEY (mission_id, revision, reference_id),
    UNIQUE (mission_id, revision, ordinal),
    FOREIGN KEY (mission_id, revision)
        REFERENCES specify_revisions (mission_id, revision) ON DELETE CASCADE
);
