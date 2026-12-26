CREATE TABLE blood_skill_files (
    skill_id TEXT NOT NULL CHECK(length(skill_id) = 36),
    revision INTEGER NOT NULL CHECK(revision >= 1),
    path TEXT NOT NULL CHECK(length(CAST(path AS BLOB)) BETWEEN 1 AND 512),
    content TEXT NOT NULL CHECK(length(CAST(content AS BLOB)) <= 12582912),
    PRIMARY KEY(skill_id, revision, path),
    FOREIGN KEY(skill_id, revision) REFERENCES blood_skill_versions(skill_id, revision)
) STRICT;
CREATE TABLE blood_skill_install_requests (
    request_id TEXT PRIMARY KEY NOT NULL CHECK(length(request_id) = 36),
    payload TEXT NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN ('managed','local','project')),
    external_id TEXT NOT NULL,
    skill_id TEXT NOT NULL CHECK(length(skill_id) = 36),
    revision INTEGER NOT NULL CHECK(revision >= 1)
) STRICT;
CREATE TABLE blood_skill_origins (
    kind TEXT NOT NULL CHECK(kind IN ('managed','local','project')),
    external_id TEXT NOT NULL CHECK(length(external_id) > 0),
    request_id TEXT NOT NULL CHECK(length(request_id) = 36),
    source TEXT NOT NULL,
    slug TEXT NOT NULL,
    expected_revision INTEGER NOT NULL CHECK(expected_revision >= 0),
    skill_id TEXT NOT NULL CHECK(length(skill_id) = 36),
    revision INTEGER NOT NULL CHECK(revision >= 1),
    fingerprint TEXT NOT NULL,
    PRIMARY KEY(kind, external_id),
    UNIQUE(kind, source, slug)
) STRICT;
