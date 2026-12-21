-- One logical read-only operation, many fenced physical attempts. Nothing dispatches on startup.
CREATE TABLE IF NOT EXISTS assessment_sessions (
    id TEXT PRIMARY KEY, parent TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL CHECK(kind IN ('worker','merge')), mission TEXT NOT NULL,
    seal TEXT NOT NULL, selection TEXT NOT NULL CHECK(json_valid(selection)), cwd_identity TEXT NOT NULL,
    active TEXT NOT NULL UNIQUE
) STRICT;
CREATE TABLE IF NOT EXISTS assessment_attempts (
    id TEXT PRIMARY KEY, session TEXT NOT NULL REFERENCES assessment_sessions(id),
    previous TEXT UNIQUE REFERENCES assessment_attempts(id),
    state TEXT NOT NULL CHECK(state IN ('reserved','running','interrupted','unknown','closed','cancelled','completed')),
    witness TEXT CHECK(witness IS NULL OR json_valid(witness)), partial TEXT NOT NULL DEFAULT '',
    submission TEXT CHECK(submission IS NULL OR json_valid(submission)),
    checkpoint TEXT, position TEXT, continuity TEXT
) STRICT;
CREATE TABLE IF NOT EXISTS assessment_advisories (
    parent TEXT PRIMARY KEY REFERENCES assessment_sessions(parent),
    attempt TEXT NOT NULL UNIQUE REFERENCES assessment_attempts(id), result TEXT NOT NULL CHECK(json_valid(result))
) STRICT;
UPDATE assessment_attempts SET state='unknown' WHERE state IN ('reserved','running');
SELECT id,parent,kind,mission,seal,selection,cwd_identity,active FROM assessment_sessions LIMIT 0;
SELECT id,session,previous,state,witness,partial,submission,checkpoint,position,continuity FROM assessment_attempts LIMIT 0;
SELECT parent,attempt,result FROM assessment_advisories LIMIT 0;
