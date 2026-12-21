-- A logical Slice keeps this opaque address through replacement attempts.
CREATE TABLE IF NOT EXISTS worker_workspace_targets(
    build_id TEXT NOT NULL, slice_id TEXT NOT NULL, target TEXT NOT NULL UNIQUE,
    PRIMARY KEY(build_id,slice_id)
) STRICT;
CREATE TABLE IF NOT EXISTS worker_workspace_seals(
    operation_id TEXT PRIMARY KEY REFERENCES worker_runs(operation_id),
    authority TEXT NOT NULL, round INTEGER NOT NULL, phase_version INTEGER NOT NULL,
    offered INTEGER NOT NULL DEFAULT 0 CHECK(offered IN(0,1)), skills TEXT
) STRICT;
CREATE TABLE IF NOT EXISTS worker_workspace_claims(
    prior TEXT PRIMARY KEY REFERENCES worker_runs(operation_id),
    successor TEXT NOT NULL UNIQUE REFERENCES worker_runs(operation_id),
    target TEXT NOT NULL REFERENCES worker_workspace_targets(target),
    request_id TEXT NOT NULL REFERENCES workspace_recovery_requests(request_id),
    round INTEGER NOT NULL, phase_version INTEGER NOT NULL
) STRICT;
CREATE TRIGGER IF NOT EXISTS worker_workspace_address AFTER INSERT ON lifecycle_current_workers
WHEN NOT EXISTS(SELECT 1 FROM worker_workspace_targets WHERE build_id=NEW.build_id AND slice_id=NEW.slice_id)
BEGIN
    INSERT INTO worker_workspace_targets VALUES(NEW.build_id,NEW.slice_id,
        lower(hex(randomblob(4))||'-'||hex(randomblob(2))||'-4'||substr(hex(randomblob(2)),2)
        ||'-8'||substr(hex(randomblob(2)),2)||'-'||hex(randomblob(6))));
END;
INSERT INTO worker_workspace_targets
SELECT w.build_id,w.slice_id,lower(hex(randomblob(4))||'-'||hex(randomblob(2))||'-4'||substr(hex(randomblob(2)),2)
       ||'-8'||substr(hex(randomblob(2)),2)||'-'||hex(randomblob(6)))
FROM lifecycle_current_workers w WHERE NOT EXISTS(
    SELECT 1 FROM worker_workspace_targets t WHERE t.build_id=w.build_id AND t.slice_id=w.slice_id);
