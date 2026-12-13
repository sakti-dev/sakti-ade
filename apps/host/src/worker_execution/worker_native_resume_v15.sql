-- No v14 reply, permission, selection or delivery evidence is rewritten.
CREATE UNIQUE INDEX worker_native_run_key ON worker_runs(attempt_id,operation_id,generation);
CREATE TABLE worker_native_dispatches (
    attempt_id TEXT NOT NULL,
    operation_id TEXT NOT NULL PRIMARY KEY,
    generation INTEGER NOT NULL,
    adapter TEXT NOT NULL CHECK(adapter IN ('codex','pi','mistral-vibe','antigravity')),
    native_id TEXT NOT NULL CHECK(length(CAST(native_id AS BLOB)) BETWEEN 1 AND 256),
    fingerprint TEXT NOT NULL CHECK(length(fingerprint)=64),
    origin TEXT CHECK(origin IN ('native_resume','transcript_rebuild')),
    previous_operation TEXT REFERENCES worker_native_boundaries(operation_id),
    CHECK ((origin IS NULL) = (previous_operation IS NULL)),
    UNIQUE(attempt_id,operation_id,generation),
    FOREIGN KEY(attempt_id,operation_id,generation)
        REFERENCES worker_runs(attempt_id,operation_id,generation)
);
-- Even an interrupted dispatch cannot donate an ID to another attempt.
CREATE UNIQUE INDEX worker_native_owner ON worker_native_dispatches(adapter,native_id)
    WHERE origin IS NULL OR origin='transcript_rebuild';
CREATE TABLE worker_native_boundaries (
    attempt_id TEXT NOT NULL,
    operation_id TEXT NOT NULL PRIMARY KEY,
    generation INTEGER NOT NULL,
    clean_oid TEXT NOT NULL CHECK(length(clean_oid) IN (40,64)),
    UNIQUE(attempt_id,generation),
    FOREIGN KEY(attempt_id,operation_id,generation)
        REFERENCES worker_native_dispatches(attempt_id,operation_id,generation)
);
-- Burn before the fresh open. Do not move the binding until a clean reply.
CREATE TABLE worker_native_missing (
    previous_operation TEXT NOT NULL PRIMARY KEY REFERENCES worker_native_boundaries(operation_id),
    attempt_id TEXT NOT NULL,
    operation_id TEXT NOT NULL UNIQUE,
    generation INTEGER NOT NULL,
    FOREIGN KEY(attempt_id,operation_id,generation)
        REFERENCES worker_runs(attempt_id,operation_id,generation)
);
CREATE TRIGGER worker_native_dispatch_guard BEFORE INSERT ON worker_native_dispatches
WHEN NOT EXISTS (
    SELECT 1 FROM worker_runs r
    WHERE r.attempt_id=NEW.attempt_id AND r.operation_id=NEW.operation_id
      AND r.generation=NEW.generation AND r.dispatch='dispatched'
      AND r.process_group IS NOT NULL AND r.reaped=0 AND r.error_code IS NULL
) OR (NEW.previous_operation IS NULL AND EXISTS (
    SELECT 1 FROM worker_native_dispatches WHERE attempt_id=NEW.attempt_id
)) OR (NEW.previous_operation IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM worker_native_boundaries b JOIN worker_native_dispatches d USING(operation_id)
    JOIN worker_chat_messages m ON m.attempt_id=b.attempt_id
    WHERE b.attempt_id=NEW.attempt_id AND b.operation_id=NEW.previous_operation
      AND m.operation_id=NEW.operation_id AND m.status='dispatching'
      AND b.generation<NEW.generation AND d.adapter=NEW.adapter
      AND d.fingerprint=NEW.fingerprint
      AND NOT EXISTS (SELECT 1 FROM worker_native_dispatches n
                      WHERE n.attempt_id=b.attempt_id AND n.generation>b.generation)
      AND ((NEW.origin='native_resume' AND NEW.native_id=d.native_id AND NOT EXISTS
               (SELECT 1 FROM worker_native_missing WHERE previous_operation=b.operation_id))
        OR (NEW.origin='transcript_rebuild' AND NEW.native_id!=d.native_id AND EXISTS
               (SELECT 1 FROM worker_native_missing WHERE previous_operation=b.operation_id
                AND attempt_id=NEW.attempt_id AND operation_id=NEW.operation_id AND generation=NEW.generation)))
))
BEGIN SELECT RAISE(ABORT,'invalid native dispatch'); END;
CREATE TRIGGER worker_native_boundary_guard BEFORE INSERT ON worker_native_boundaries
WHEN NOT EXISTS (
    SELECT 1 FROM worker_runs r JOIN worker_chat_attempts a USING(attempt_id)
    LEFT JOIN worker_chat_messages m USING(attempt_id,operation_id)
    WHERE r.attempt_id=NEW.attempt_id AND r.operation_id=NEW.operation_id
      AND r.generation=NEW.generation AND r.reaped=1 AND r.dispatch='dispatched'
      AND r.error_code IS NULL AND r.process_group IS NOT NULL AND a.clean_oid=NEW.clean_oid
      AND a.state IN ('open','closing') AND (m.seq IS NULL OR m.status='replied')
      AND NOT EXISTS (SELECT 1 FROM worker_runs n WHERE n.attempt_id=r.attempt_id
                      AND n.generation>r.generation)
)
BEGIN SELECT RAISE(ABORT,'invalid native boundary'); END;
