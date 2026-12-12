-- Applied by the integration-owned 5 -> 6 migration, under the Host lock.
CREATE TABLE specify_turns(
 seq INTEGER PRIMARY KEY,
 turn_id TEXT UNIQUE NOT NULL,
 mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
 request_id TEXT UNIQUE NOT NULL,
 prompt TEXT NOT NULL CHECK(length(CAST(prompt AS BLOB)) BETWEEN 1 AND 8192),
 selection TEXT NOT NULL,
 revision_at_submit INTEGER NOT NULL CHECK(revision_at_submit BETWEEN 0 AND 4294967295),
 state TEXT NOT NULL CHECK(state IN ('queued','running','completed','failed','cancelled','interrupted')),
 reply TEXT NOT NULL DEFAULT '' CHECK(length(CAST(reply AS BLOB)) <= 32768),
 error TEXT,
 cancel_requested INTEGER NOT NULL DEFAULT 0 CHECK(cancel_requested IN (0,1)),
 dispatch_evidence TEXT CHECK(dispatch_evidence IN ('not_dispatched','dispatched')),
 CHECK((state IN ('queued','running','completed')) = (error IS NULL)),
 CHECK(state != 'cancelled' OR error = 'user_cancelled'),
 CHECK(state != 'interrupted' OR error = 'host_interrupted')
);
CREATE UNIQUE INDEX specify_one_active ON specify_turns(mission_id) WHERE state IN ('queued','running');
CREATE INDEX specify_transcript ON specify_turns(mission_id,seq);
CREATE INDEX specify_queue ON specify_turns(seq) WHERE state='queued';
CREATE TABLE specify_revisions(
 mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
 revision INTEGER NOT NULL CHECK(revision BETWEEN 1 AND 4294967295),
 origin TEXT NOT NULL CHECK(origin IN ('leader','user')),
 source_turn_id TEXT UNIQUE REFERENCES specify_turns(turn_id),
 content TEXT NOT NULL CHECK(length(CAST(content AS BLOB)) <= 65536),
 PRIMARY KEY(mission_id, revision),
 CHECK((origin='leader')=(source_turn_id IS NOT NULL))
);
CREATE TABLE specify_approvals(
 mission_id TEXT NOT NULL,
 revision INTEGER NOT NULL,
 PRIMARY KEY(mission_id,revision),
 FOREIGN KEY(mission_id,revision) REFERENCES specify_revisions(mission_id,revision)
);
CREATE TABLE specify_operations(
 request_id TEXT PRIMARY KEY NOT NULL,
 mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
 kind TEXT NOT NULL CHECK(kind IN ('turn','cancel','save','approve')),
 payload TEXT NOT NULL,
 result_key TEXT NOT NULL
);
