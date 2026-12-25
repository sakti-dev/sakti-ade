alter table build_authorizations add column verification_check_sha256 TEXT CHECK(length(verification_check_sha256)=64);
CREATE TABLE specify_verification_check_snapshots(
 mission_id TEXT NOT NULL,
 revision INTEGER NOT NULL,
 project_id TEXT NOT NULL,
 path TEXT NOT NULL,
 sha256 TEXT NOT NULL CHECK(length(sha256)=64),
 content BLOB NOT NULL CHECK(length(content) BETWEEN 1 AND 16384),
 PRIMARY KEY(mission_id,revision),
 FOREIGN KEY(mission_id,revision) REFERENCES specify_revisions(mission_id,revision)
);
