-- Additive, after the Worker schema. The integrator owns user_version.
-- One live request per attempt, many decisions over its lifetime. No bearer
-- material or provider resumption token can be recovered from these records.
CREATE TABLE worker_action_requests (
    permission_id TEXT PRIMARY KEY,
    attempt_id TEXT NOT NULL REFERENCES worker_control(attempt_id),
    operation_id TEXT NOT NULL REFERENCES worker_runs(operation_id),
    action_sha256 TEXT NOT NULL CHECK(length(action_sha256)=64 AND action_sha256 NOT GLOB '*[^0-9a-f]*'),
    context_sha256 TEXT NOT NULL CHECK(length(context_sha256)=64 AND context_sha256 NOT GLOB '*[^0-9a-f]*'),
    summary TEXT NOT NULL CHECK(length(CAST(summary AS BLOB)) BETWEEN 1 AND 1024),
    mode TEXT NOT NULL CHECK(mode IN ('ask_for_approval','accept_edits')),
    selection_json TEXT NOT NULL,
    path TEXT NOT NULL,
    directory_id TEXT NOT NULL,
    checkpoint TEXT,
    base_commit TEXT NOT NULL,
    branch TEXT NOT NULL,
    round INTEGER NOT NULL,
    phase_version INTEGER NOT NULL,
    automatic INTEGER NOT NULL CHECK(automatic IN (0,1)),
    decision TEXT CHECK(decision IN ('allow','deny')),
    disposition TEXT NOT NULL DEFAULT 'open' CHECK(disposition IN ('open','claimed','abandoned')),
    CHECK(automatic=0 OR decision IS 'allow'),
    UNIQUE(permission_id,attempt_id,operation_id,action_sha256,context_sha256,decision)
);
CREATE UNIQUE INDEX worker_action_live ON worker_action_requests(attempt_id)
    WHERE disposition='open';
CREATE INDEX worker_actions_by_run ON worker_action_requests(operation_id);

-- A receipt means this exact decision was claimed before answering the hook.
-- It is not proof of tool execution, successful provider exit or a Worker result.
CREATE TABLE worker_action_receipts (
    permission_id TEXT PRIMARY KEY,
    attempt_id TEXT NOT NULL,
    operation_id TEXT NOT NULL,
    action_sha256 TEXT NOT NULL,
    context_sha256 TEXT NOT NULL,
    decision TEXT NOT NULL CHECK(decision IN ('allow','deny')),
    FOREIGN KEY(permission_id,attempt_id,operation_id,action_sha256,context_sha256,decision)
        REFERENCES worker_action_requests(permission_id,attempt_id,operation_id,action_sha256,context_sha256,decision)
);

-- Legacy checkpoints cannot confer new authority. Retain their public history,
-- original worktree and frozen attempt; use explicit recovery, not Resume All.
UPDATE lifecycle_worker_attempts SET state='needs_attention',
       error_code='fresh_approval_required',version=version+1
 WHERE state IN ('waiting_permission','paused','interrupted','prepared')
   AND attempt_id IN (SELECT attempt_id FROM worker_control WHERE permission_id IS NOT NULL);
UPDATE worker_control SET safe=0,intent=NULL WHERE permission_id IS NOT NULL
   AND attempt_id IN (SELECT attempt_id FROM lifecycle_worker_attempts
                      WHERE error_code='fresh_approval_required');

-- Shared currentness predicate for HTTP decisions, public lookup and claim CAS.
CREATE VIEW worker_live_actions AS
SELECT p.* FROM worker_action_requests p
JOIN worker_runs r ON r.operation_id=p.operation_id AND r.attempt_id=p.attempt_id
JOIN worker_control k ON k.attempt_id=p.attempt_id
JOIN lifecycle_worker_attempts w ON w.attempt_id=p.attempt_id
JOIN lifecycle_current_workers x ON x.attempt_id=w.attempt_id
JOIN slice_attempts a ON a.attempt_id=w.attempt_id AND a.build_id=w.build_id
    AND a.project_id=w.project_id AND a.slice_id=w.slice_id
JOIN lifecycle_state s ON s.build_id=w.build_id
JOIN worker_modes m ON m.build_id=w.build_id
JOIN build_authorizations b ON b.build_id=w.build_id
JOIN mission_approvals user ON user.mission_id=b.mission_id
WHERE p.disposition='open' AND r.reaped=0 AND r.dispatch='dispatched'
    AND r.process_group IS NOT NULL AND r.generation=w.version
    AND w.state='running' AND a.state='prepared' AND k.intent IS NULL
    AND p.mode=m.mode AND p.mode=w.permission_mode AND k.checkpoint IS p.checkpoint
    AND k.selection_json=p.selection_json AND user.selection_json=k.selection_json
    AND w.path=p.path AND a.path=p.path AND w.directory_id=p.directory_id
    AND a.directory_id=p.directory_id AND w.base_commit=p.base_commit
    AND a.base_commit=p.base_commit AND w.branch=p.branch AND a.branch=p.branch
    AND s.phase='build' AND s.round=p.round AND s.version=p.phase_version
    AND s.resume_required=0 AND NOT EXISTS (
        SELECT 1 FROM lifecycle_integrations i WHERE i.build_id=w.build_id AND i.slice_id=w.slice_id
    );
