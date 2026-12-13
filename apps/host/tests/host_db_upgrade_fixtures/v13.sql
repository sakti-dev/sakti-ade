-- Frozen Host v13 database (before Worker recovery and native resumption).
-- This is a historical schema snapshot, not a second migration runner.
-- Keep it independent of how the current binary organizes or loads its SQL.
PRAGMA foreign_keys=ON;
BEGIN;

CREATE TABLE projects (
    project_id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    root_path TEXT NOT NULL,
    common_dir TEXT UNIQUE NOT NULL
);
CREATE TABLE plan_turns (
    sequence INTEGER PRIMARY KEY,
    request_id TEXT NOT NULL UNIQUE,
    status TEXT NOT NULL,
    user_text TEXT NOT NULL,
    assistant_text TEXT NOT NULL DEFAULT '',
    error_code TEXT,
    error_project_id TEXT REFERENCES projects(project_id),
    CHECK (
      (status IN ('running','completed') AND error_code IS NULL AND error_project_id IS NULL)
      OR (status = 'interrupted' AND error_code IS NOT NULL
          AND error_code = 'host_interrupted' AND error_project_id IS NULL)
      OR (status = 'failed' AND error_code IS NOT NULL AND (
           (error_code = 'project_unavailable' AND error_project_id IS NOT NULL)
           OR (error_project_id IS NULL AND error_code IN (
               'harness_unavailable','harness_auth_required','harness_failed',
               'harness_timeout','reply_too_large'))))
    )
);

CREATE UNIQUE INDEX only_one_running ON plan_turns(status) WHERE status='running';

CREATE TABLE explorations (
    exploration_id TEXT PRIMARY KEY NOT NULL,
    request_id TEXT NOT NULL UNIQUE REFERENCES plan_turns(request_id),
    status TEXT NOT NULL,
    findings_text TEXT NOT NULL DEFAULT '',
    error_code TEXT,
    error_project_id TEXT REFERENCES projects(project_id),
    CHECK (
      (status IN ('running','completed') AND error_code IS NULL AND error_project_id IS NULL)
      OR (status = 'interrupted' AND error_code IS NOT NULL
          AND error_code = 'host_interrupted' AND error_project_id IS NULL)
      OR (status = 'failed' AND error_code IS NOT NULL AND (
           (error_code = 'project_unavailable' AND error_project_id IS NOT NULL)
           OR (error_project_id IS NULL AND error_code IN (
               'harness_unavailable','harness_auth_required','harness_failed',
               'harness_timeout','reply_too_large'))))
    ),
    FOREIGN KEY (exploration_id, error_project_id)
        REFERENCES exploration_projects(exploration_id, project_id) DEFERRABLE INITIALLY DEFERRED
);
CREATE TABLE exploration_projects (
    exploration_id TEXT NOT NULL REFERENCES explorations(exploration_id),
    project_id TEXT NOT NULL REFERENCES projects(project_id),
    name TEXT NOT NULL,
    commit_id TEXT,
    PRIMARY KEY(exploration_id, project_id)
);

CREATE TABLE agents_profiles (
    sequence INTEGER PRIMARY KEY,
    profile_id TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    configuration TEXT NOT NULL
);
CREATE TABLE agents_preferences (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    revision INTEGER NOT NULL CHECK (revision BETWEEN 0 AND 4294967295),
    default_selection TEXT
);
INSERT INTO agents_preferences(singleton, revision) VALUES (1, 0);
CREATE TABLE agents_ranking (
    agent_id TEXT PRIMARY KEY NOT NULL,
    pinned INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
    explicit_selections INTEGER NOT NULL DEFAULT 0 CHECK (explicit_selections BETWEEN 0 AND 4294967295)
);
CREATE TABLE agents_operations (
    request_id TEXT PRIMARY KEY NOT NULL,
    action TEXT NOT NULL CHECK (action IN ('profile', 'preferences', 'selection')),
    payload TEXT NOT NULL,
    profile_id TEXT REFERENCES agents_profiles(profile_id),
    CHECK ((action = 'profile') = (profile_id IS NOT NULL))
);

CREATE TABLE mission_proposals (
    sequence INTEGER PRIMARY KEY,
    proposal_id TEXT UNIQUE NOT NULL,
    origin_id TEXT UNIQUE NOT NULL,
    current_revision INTEGER NOT NULL CHECK(current_revision BETWEEN 1 AND 4294967295)
);
CREATE TABLE mission_revisions (
    proposal_id TEXT NOT NULL REFERENCES mission_proposals(proposal_id),
    revision INTEGER NOT NULL CHECK(revision BETWEEN 1 AND 4294967295),
    draft_json TEXT NOT NULL,
    evidence_json TEXT NOT NULL,
    PRIMARY KEY(proposal_id, revision)
);
CREATE TABLE mission_approvals (
    sequence INTEGER PRIMARY KEY,
    mission_id TEXT UNIQUE NOT NULL,
    proposal_id TEXT UNIQUE NOT NULL,
    revision INTEGER NOT NULL,
    conversation_id TEXT UNIQUE NOT NULL,
    brief_json TEXT NOT NULL,
    selection_json TEXT NOT NULL,
    FOREIGN KEY(proposal_id, revision) REFERENCES mission_revisions(proposal_id, revision)
);
CREATE TABLE mission_members (
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    ordinal INTEGER NOT NULL,
    project_id TEXT NOT NULL,
    project_json TEXT NOT NULL,
    PRIMARY KEY(mission_id, ordinal),
    UNIQUE(mission_id, project_id)
);
CREATE TABLE mission_attempts (
    sequence INTEGER PRIMARY KEY,
    attempt_id TEXT UNIQUE NOT NULL,
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    state TEXT NOT NULL CHECK(state IN ('queued','running','failed','completed','interrupted')),
    reply TEXT NOT NULL DEFAULT '',
    error_code TEXT,
    CHECK((state IN ('queued','running','completed') AND error_code IS NULL)
       OR (state='interrupted' AND error_code='host_interrupted' AND error_code IS NOT NULL)
       OR (state='failed' AND error_code IS NOT NULL))
);
CREATE UNIQUE INDEX mission_one_active_attempt ON mission_attempts(mission_id) WHERE state IN ('queued','running');
CREATE INDEX mission_attempt_history ON mission_attempts(mission_id, sequence);
CREATE INDEX mission_queued_attempts ON mission_attempts(sequence) WHERE state='queued';
CREATE TABLE mission_operations (
    request_id TEXT PRIMARY KEY NOT NULL,
    operation TEXT NOT NULL,
    target TEXT NOT NULL,
    payload TEXT NOT NULL,
    result_id TEXT NOT NULL
);

CREATE TABLE mission_preparations (
    request_id TEXT PRIMARY KEY REFERENCES plan_turns(request_id),
    state TEXT NOT NULL CHECK(state IN ('skipped','running','done','failed'))
);

CREATE TABLE mission_delivery_gate (
 mission_id TEXT PRIMARY KEY NOT NULL REFERENCES mission_approvals(mission_id),
 spec_revision INTEGER NOT NULL CHECK(spec_revision BETWEEN 1 AND 4294967295),
 approved_revision INTEGER CHECK(approved_revision BETWEEN 1 AND spec_revision),
 build_id TEXT UNIQUE
);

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

CREATE TABLE build_authorizations (
    build_id TEXT PRIMARY KEY NOT NULL,
    mission_id TEXT NOT NULL UNIQUE REFERENCES mission_delivery_gate(mission_id),
    revision INTEGER NOT NULL CHECK (revision BETWEEN 1 AND 4294967295),
    specification TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('preparing','ready','failed','interrupted')),
    error TEXT,
    CHECK ((state IN ('failed','interrupted')) = (error IS NOT NULL))
);
CREATE INDEX build_pending ON build_authorizations(state);
CREATE TABLE build_members (
    build_id TEXT NOT NULL REFERENCES build_authorizations(build_id),
    project_id TEXT NOT NULL,
    base_branch TEXT NOT NULL,
    base_commit TEXT NOT NULL,
    branch TEXT NOT NULL,
    location TEXT NOT NULL,
    directory_id TEXT,
    projection_id TEXT,
    path TEXT,
    state TEXT NOT NULL CHECK (state IN ('pending','creating','ready','failed','needs_attention')),
    error TEXT,
    CHECK ((state IN ('failed','needs_attention')) = (error IS NOT NULL)),
    CHECK (state != 'ready' OR (directory_id IS NOT NULL AND projection_id IS NOT NULL AND path IS NOT NULL)),
    PRIMARY KEY (build_id,project_id)
);
CREATE TABLE build_operations (
    request_id TEXT PRIMARY KEY NOT NULL,
    build_id TEXT NOT NULL REFERENCES build_authorizations(build_id),
    kind TEXT NOT NULL CHECK (kind IN ('approve','retry')),
    payload TEXT NOT NULL
);

CREATE TABLE slice_generations (
    build_id TEXT PRIMARY KEY NOT NULL REFERENCES build_authorizations(build_id),
    operation_id TEXT UNIQUE NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('planning','ready','failed','interrupted')),
    error_code TEXT,
    graph TEXT,
    CHECK ((state='ready') = (graph IS NOT NULL)),
    CHECK ((state IN ('failed','interrupted')) = (error_code IS NOT NULL)),
    CHECK (error_code IS NULL OR
           (state='failed' AND error_code IN ('graph_invalid','planning_failed','project_unavailable')) OR
           (state='interrupted' AND error_code='host_interrupted'))
);
CREATE TRIGGER slice_terminal BEFORE UPDATE ON slice_generations
WHEN OLD.state!='planning' OR NEW.build_id!=OLD.build_id OR NEW.operation_id!=OLD.operation_id
BEGIN SELECT RAISE(ABORT,'terminal generation'); END;

CREATE TABLE slice_cursor (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    last_mission TEXT REFERENCES mission_approvals(mission_id)
);
INSERT INTO slice_cursor VALUES(1,NULL);
CREATE TABLE slice_attempts (
    build_id TEXT NOT NULL REFERENCES slice_generations(build_id),
    slice_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL UNIQUE,
    base_commit TEXT NOT NULL CHECK(length(base_commit) IN (40,64)),
    branch TEXT NOT NULL UNIQUE,
    path TEXT NOT NULL UNIQUE,
    directory_id TEXT,
    state TEXT NOT NULL CHECK(state IN ('preparing','prepared','needs_attention')),
    error_code TEXT CHECK(error_code IN ('project_unavailable','preparation_failed','needs_attention')),
    PRIMARY KEY(build_id,slice_id),
    FOREIGN KEY(build_id,project_id) REFERENCES build_members(build_id,project_id),
    CHECK((state='needs_attention') = (error_code IS NOT NULL)),
    CHECK(state!='prepared' OR directory_id IS NOT NULL)
);

CREATE TABLE mission_diff_incidents (
    sequence INTEGER PRIMARY KEY,
    incident_id TEXT NOT NULL UNIQUE,
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    project_id TEXT NOT NULL,
    build_id TEXT NOT NULL,
    reason TEXT NOT NULL CHECK (reason IN ('worktree_unavailable','base_unavailable')),
    active INTEGER NOT NULL DEFAULT 1 CHECK (active IN (0,1))
);
CREATE UNIQUE INDEX mission_diff_one_active
    ON mission_diff_incidents(mission_id, project_id) WHERE active=1;
CREATE INDEX mission_diff_history
    ON mission_diff_incidents(mission_id, project_id, sequence);

CREATE TABLE mission_diff_pending_wakes (
    sequence INTEGER PRIMARY KEY,
    incident_id TEXT NOT NULL UNIQUE REFERENCES mission_diff_incidents(incident_id)
);

CREATE TABLE lifecycle_state (
    build_id TEXT PRIMARY KEY REFERENCES build_authorizations(build_id),
    phase TEXT NOT NULL CHECK(phase IN ('build','verify','in_review','done')),
    round INTEGER NOT NULL CHECK(round BETWEEN 1 AND 4294967295),
    version INTEGER NOT NULL CHECK(version >= 1),
    review_id TEXT,
    resume_required INTEGER NOT NULL DEFAULT 0 CHECK(resume_required IN (0,1)),
    blocker TEXT
);

CREATE TABLE lifecycle_worker_attempts (
    attempt_id TEXT PRIMARY KEY,
    build_id TEXT NOT NULL,
    slice_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    base_commit TEXT NOT NULL CHECK(length(base_commit) IN (40,64)),
    branch TEXT NOT NULL UNIQUE,
    path TEXT NOT NULL UNIQUE,
    directory_id TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN (
        'prepared','starting','running','waiting_permission','pausing','paused',
        'completed','failed','interrupted','cancelled','needs_attention'
    )),
    version INTEGER NOT NULL CHECK(version >= 1),
    permission_mode TEXT NOT NULL CHECK(permission_mode IN ('ask_for_approval','accept_edits','full_access')),
    error_code TEXT,
    UNIQUE(attempt_id,build_id,slice_id,project_id),
    FOREIGN KEY(build_id,project_id) REFERENCES build_members(build_id,project_id)
);
CREATE TABLE lifecycle_current_workers (
    build_id TEXT NOT NULL,
    slice_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL UNIQUE,
    PRIMARY KEY(build_id,slice_id),
    FOREIGN KEY(attempt_id,build_id,slice_id,project_id)
        REFERENCES lifecycle_worker_attempts(attempt_id,build_id,slice_id,project_id)
);
CREATE TABLE lifecycle_completed_attempts (
    attempt_id TEXT PRIMARY KEY REFERENCES lifecycle_worker_attempts(attempt_id),
    result_commit TEXT NOT NULL CHECK(length(result_commit) IN (40,64))
);

CREATE TABLE lifecycle_integrations (
    build_id TEXT NOT NULL,
    slice_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL UNIQUE REFERENCES lifecycle_completed_attempts(attempt_id),
    previous_mission_commit TEXT NOT NULL CHECK(length(previous_mission_commit) IN (40,64)),
    mission_commit TEXT NOT NULL CHECK(length(mission_commit) IN (40,64)),
    PRIMARY KEY(build_id,slice_id),
    FOREIGN KEY(attempt_id,build_id,slice_id,project_id)
        REFERENCES lifecycle_worker_attempts(attempt_id,build_id,slice_id,project_id)
);

CREATE TABLE lifecycle_leader_events (
    event_id TEXT PRIMARY KEY,
    build_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN ('integration_conflict','diff_unavailable')),
    source_id TEXT NOT NULL,
    UNIQUE(kind,source_id),
    FOREIGN KEY(build_id,project_id) REFERENCES build_members(build_id,project_id)
);

CREATE TABLE lifecycle_rework (
    build_id TEXT NOT NULL REFERENCES lifecycle_state(build_id),
    round INTEGER NOT NULL CHECK(round >= 2),
    graph_json TEXT NOT NULL,
    PRIMARY KEY(build_id,round)
);
CREATE TABLE lifecycle_reviews (
    review_id TEXT PRIMARY KEY,
    build_id TEXT NOT NULL REFERENCES lifecycle_state(build_id),
    round INTEGER NOT NULL CHECK(round >= 1),
    input_json TEXT NOT NULL,
    verdict_json TEXT
);

CREATE TABLE lifecycle_merged_projects (
    build_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    review_id TEXT NOT NULL REFERENCES lifecycle_reviews(review_id),
    target_branch TEXT NOT NULL,
    reviewed_mission_commit TEXT NOT NULL CHECK(length(reviewed_mission_commit) IN (40,64)),
    merged_commit TEXT NOT NULL CHECK(length(merged_commit) IN (40,64)),
    PRIMARY KEY(build_id,project_id),
    FOREIGN KEY(build_id,project_id) REFERENCES build_members(build_id,project_id)
);

CREATE TABLE worker_modes (
    build_id TEXT PRIMARY KEY REFERENCES lifecycle_state(build_id),
    mode TEXT NOT NULL CHECK(mode IN ('ask_for_approval','accept_edits','full_access'))
);
CREATE TABLE worker_commands (
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    request_id TEXT NOT NULL,
    payload TEXT NOT NULL,
    PRIMARY KEY(mission_id,request_id)
);
CREATE TABLE worker_resumes (
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    request_id TEXT NOT NULL,
    PRIMARY KEY(mission_id,request_id)
);
CREATE TABLE worker_control (
    attempt_id TEXT PRIMARY KEY REFERENCES lifecycle_worker_attempts(attempt_id),
    selection_json TEXT NOT NULL,
    intent TEXT CHECK(intent IN ('pause','cancel','retry','resume')),
    checkpoint TEXT CHECK(length(CAST(checkpoint AS BLOB)) BETWEEN 1 AND 4096),
    permission_id TEXT,
    safe INTEGER NOT NULL DEFAULT 1 CHECK(safe IN (0,1))
);
CREATE TABLE worker_runs (
    operation_id TEXT PRIMARY KEY,
    attempt_id TEXT NOT NULL REFERENCES worker_control(attempt_id),
    generation INTEGER NOT NULL CHECK(generation>0),
    dispatch TEXT NOT NULL CHECK(dispatch IN ('not_dispatched','unknown','dispatched')),
    reaped INTEGER NOT NULL DEFAULT 0 CHECK(reaped IN (0,1)),
    process_group INTEGER CHECK(process_group>1),
    error_code TEXT,
    output TEXT NOT NULL DEFAULT '' CHECK(length(CAST(output AS BLOB))<=32768),
    UNIQUE(attempt_id,generation)
);
CREATE UNIQUE INDEX worker_one_unreaped ON worker_runs(attempt_id) WHERE reaped=0;
CREATE TABLE worker_permissions (
    permission_id TEXT PRIMARY KEY,
    attempt_id TEXT NOT NULL REFERENCES worker_control(attempt_id),
    operation_id TEXT NOT NULL UNIQUE REFERENCES worker_runs(operation_id),
    summary TEXT NOT NULL CHECK(length(CAST(summary AS BLOB)) BETWEEN 1 AND 1024),
    decision TEXT CHECK(decision IN ('allow','deny')),
    applied_by TEXT UNIQUE REFERENCES worker_runs(operation_id)
);

CREATE TABLE wi_operations (
    seq INTEGER PRIMARY KEY,
    operation_id TEXT UNIQUE NOT NULL,
    build_id TEXT NOT NULL,
    slice_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL REFERENCES lifecycle_completed_attempts(attempt_id),
    evidence TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN
        ('checking','applying','recovering','integrated','needs_attention','conflict')),
    before_oid TEXT,
    candidate TEXT,
    error_code TEXT CHECK(error_code IN
        ('host_interrupted','stale_state','integration_conflict','worktree_changed','unproven_result')),
    CHECK((state IN ('conflict','needs_attention')) = (error_code IS NOT NULL)),
    CHECK(state NOT IN ('applying','recovering','integrated')
        OR (before_oid IS NOT NULL AND candidate IS NOT NULL)),
    FOREIGN KEY(attempt_id,build_id,slice_id,project_id)
        REFERENCES lifecycle_worker_attempts(attempt_id,build_id,slice_id,project_id)
);
CREATE UNIQUE INDEX wi_project_owner ON wi_operations(project_id)
    WHERE state IN ('checking','applying','recovering');
CREATE INDEX wi_history ON wi_operations(attempt_id,seq);
CREATE TABLE wi_retries (
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    request_id TEXT NOT NULL,
    previous TEXT NOT NULL UNIQUE REFERENCES wi_operations(operation_id),
    expected_tip TEXT NOT NULL,
    evidence TEXT NOT NULL,
    PRIMARY KEY(mission_id,request_id)
);
CREATE TABLE wi_resumes (
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    request_id TEXT NOT NULL,
    build_id TEXT NOT NULL REFERENCES lifecycle_state(build_id),
    PRIMARY KEY(mission_id,request_id)
);

CREATE VIEW wi_current AS
    SELECT a.*, c.result_commit, b.mission_id, q.operation_id, q.state AS status,
           q.error_code AS failure, r.expected_tip, i.attempt_id AS winner,
           i.previous_mission_commit, i.mission_commit
    FROM lifecycle_worker_attempts a
    JOIN lifecycle_current_workers w USING(attempt_id,build_id,slice_id,project_id)
    JOIN lifecycle_completed_attempts c USING(attempt_id)
    JOIN build_authorizations b USING(build_id)
    JOIN mission_delivery_gate g USING(mission_id,build_id)
    LEFT JOIN wi_operations q ON q.seq=(
        SELECT max(seq) FROM wi_operations WHERE attempt_id=a.attempt_id)
    LEFT JOIN wi_retries r ON r.previous=q.operation_id
    LEFT JOIN lifecycle_integrations i ON i.build_id=a.build_id AND i.slice_id=a.slice_id
    WHERE a.state='completed' AND b.state='ready'
      AND g.spec_revision=b.revision AND g.approved_revision=b.revision;

CREATE TABLE wi_delivery (
    seq INTEGER PRIMARY KEY,
    event_id TEXT UNIQUE NOT NULL REFERENCES lifecycle_leader_events(event_id),
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    revision INTEGER NOT NULL,
    selection_json TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN
        ('queued','dispatching','not_dispatched','uncertain','handled')),
    tries INTEGER NOT NULL DEFAULT 0 CHECK(tries BETWEEN 0 AND 2),
    reason TEXT,
    prior_failure TEXT
);
CREATE INDEX wi_delivery_queue ON wi_delivery(state,seq);
CREATE TABLE wi_handled (
    event_id TEXT PRIMARY KEY REFERENCES wi_delivery(event_id),
    dispatch_number INTEGER NOT NULL CHECK(dispatch_number BETWEEN 1 AND 2)
);

CREATE TABLE verify_inputs (
    review_id TEXT PRIMARY KEY REFERENCES lifecycle_reviews(review_id),
    seal TEXT NOT NULL CHECK(length(seal)=64)
);
CREATE TABLE verify_runs (
    seq INTEGER PRIMARY KEY,
    run_id TEXT NOT NULL UNIQUE,
    review_id TEXT NOT NULL REFERENCES verify_inputs(review_id),
    kind TEXT NOT NULL CHECK(kind IN ('review','leader')),
    direction TEXT CHECK(length(CAST(direction AS BLOB)) BETWEEN 1 AND 8192),
    state TEXT NOT NULL CHECK(state IN
      ('queued','running','interrupted','failed','passed','findings','accepted')),
    partial_text TEXT NOT NULL DEFAULT '' CHECK(length(CAST(partial_text AS BLOB))<=32768),
    error_code TEXT,
    dispatch TEXT CHECK(dispatch IN ('not_dispatched','dispatched')),
    CHECK((state IN ('failed','interrupted'))=(error_code IS NOT NULL))
);
CREATE UNIQUE INDEX verify_one_live ON verify_runs(review_id)
    WHERE state IN ('queued','running');
CREATE INDEX verify_history ON verify_runs(review_id,seq);
CREATE TABLE verify_requests (
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    request_id TEXT NOT NULL,
    payload TEXT NOT NULL,
    PRIMARY KEY(mission_id,request_id)
);
CREATE TABLE verify_windows (
    build_id TEXT PRIMARY KEY REFERENCES lifecycle_state(build_id),
    start_round INTEGER NOT NULL,
    allowance INTEGER NOT NULL CHECK(allowance=3),
    direction TEXT NOT NULL,
    request_id TEXT NOT NULL
);
CREATE TABLE verify_rounds (
    build_id TEXT NOT NULL,
    round INTEGER NOT NULL,
    run_id TEXT NOT NULL UNIQUE REFERENCES verify_runs(run_id),
    findings TEXT NOT NULL,
    objectives TEXT NOT NULL,
    PRIMARY KEY(build_id,round),
    FOREIGN KEY(build_id,round) REFERENCES lifecycle_rework(build_id,round)
);
CREATE TABLE verify_waiting (
    build_id TEXT PRIMARY KEY REFERENCES lifecycle_state(build_id),
    error_code TEXT NOT NULL,
    project_id TEXT
);

CREATE TABLE mission_merge_operations (
    seq INTEGER PRIMARY KEY,
    operation_id TEXT NOT NULL UNIQUE,
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    request_id TEXT NOT NULL,
    build_id TEXT NOT NULL REFERENCES lifecycle_state(build_id),
    review_id TEXT NOT NULL REFERENCES lifecycle_reviews(review_id),
    repair_project TEXT,
    authority TEXT NOT NULL,
    claimed_version INTEGER NOT NULL,
    state TEXT NOT NULL CHECK(state IN
        ('queued','running','recovering','needs_attention','awaiting_approval','done')),
    reason TEXT,
    UNIQUE(mission_id,request_id),
    FOREIGN KEY(build_id,repair_project) REFERENCES build_members(build_id,project_id)
);
CREATE UNIQUE INDEX mission_merge_owner ON mission_merge_operations(build_id)
    WHERE state IN ('queued','running','recovering');

CREATE TABLE mission_merge_steps (
    seq INTEGER PRIMARY KEY,
    operation_id TEXT NOT NULL REFERENCES mission_merge_operations(operation_id),
    project_id TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN
        ('merging','merged','conflict','repairing','accepted','aborted','uncertain','failed')),
    candidate TEXT,
    checkout_json TEXT,
    evidence_json TEXT,
    error_code TEXT,
    UNIQUE(operation_id,project_id),
    CHECK(state NOT IN ('merging','merged') OR (candidate IS NOT NULL AND checkout_json IS NOT NULL)),
    CHECK(state NOT IN ('conflict','accepted','repairing') OR evidence_json IS NOT NULL)
);
CREATE TRIGGER mission_merge_step_final BEFORE UPDATE ON mission_merge_steps
WHEN OLD.state NOT IN ('merging','repairing')
BEGIN SELECT RAISE(ABORT,'immutable merge outcome'); END;

CREATE TABLE mission_resumes (
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    request_id TEXT NOT NULL,
    build_id TEXT NOT NULL REFERENCES build_authorizations(build_id),
    completed INTEGER NOT NULL DEFAULT 0 CHECK(completed IN (0,1)),
    PRIMARY KEY(mission_id,request_id)
);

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

CREATE TRIGGER worker_selection_immutable
BEFORE UPDATE OF attempt_id,selection_json ON worker_control
WHEN OLD.attempt_id IS NOT NEW.attempt_id OR OLD.selection_json IS NOT NEW.selection_json
BEGIN
    SELECT RAISE(ABORT,'immutable Worker selection');
END;

CREATE VIEW worker_live_actions AS
SELECT p.* FROM worker_action_requests p
JOIN worker_runs r ON r.operation_id=p.operation_id AND r.attempt_id=p.attempt_id
JOIN worker_control k ON k.attempt_id=p.attempt_id
JOIN lifecycle_worker_attempts w ON w.attempt_id=p.attempt_id
JOIN lifecycle_current_workers x ON x.attempt_id=w.attempt_id AND x.build_id=w.build_id
    AND x.slice_id=w.slice_id AND x.project_id=w.project_id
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
    AND k.selection_json=p.selection_json
    AND EXISTS (
        SELECT 1 FROM (
            SELECT j.value AS decl
              FROM slice_generations g, json_each(g.graph,'$.slices') j
             WHERE g.build_id=w.build_id AND g.state='ready'
            UNION ALL
            SELECT j.value
              FROM lifecycle_rework e, json_each(e.graph_json) j
             WHERE e.build_id=w.build_id AND e.round<=s.round
        )
        WHERE json_extract(decl,'$.id')=w.slice_id
          AND json_extract(decl,'$.project_id')=w.project_id
          AND (
            (json_type(decl,'$.worker') IS NULL AND k.selection_json=user.selection_json)
            OR (json_type(decl,'$.worker')='object'
                AND json_type(k.selection_json,'$.profile_id')='null'
                AND json_extract(k.selection_json,'$.configuration.agent_id')=
                    json_extract(decl,'$.worker.agent_id')
                AND json_type(k.selection_json,'$.configuration.model')=
                    json_type(decl,'$.worker.model')
                AND json_extract(k.selection_json,'$.configuration.model') IS
                    json_extract(decl,'$.worker.model')
                AND json_type(decl,'$.worker.options')='object'
                AND json_type(k.selection_json,'$.configuration.options')='object'
                AND NOT EXISTS (
                    SELECT key,type,value FROM json_each(decl,'$.worker.options')
                    EXCEPT
                    SELECT key,type,value FROM json_each(k.selection_json,'$.configuration.options')
                )
                AND NOT EXISTS (
                    SELECT key,type,value FROM json_each(k.selection_json,'$.configuration.options')
                    EXCEPT
                    SELECT key,type,value FROM json_each(decl,'$.worker.options')
                )
            )
          )
    )
    AND w.path=p.path AND a.path=p.path AND w.directory_id=p.directory_id
    AND a.directory_id=p.directory_id AND w.base_commit=p.base_commit
    AND a.base_commit=p.base_commit AND w.branch=p.branch AND a.branch=p.branch
    AND s.phase='build' AND s.round=p.round AND s.version=p.phase_version
    AND s.resume_required=0 AND NOT EXISTS (
        SELECT 1 FROM lifecycle_integrations i WHERE i.build_id=w.build_id AND i.slice_id=w.slice_id
    );

CREATE TABLE worker_chat_attempts (
  attempt_id TEXT PRIMARY KEY NOT NULL REFERENCES lifecycle_worker_attempts(attempt_id),
  state TEXT NOT NULL CHECK(state IN ('open','closing','closed')),
  clean_oid TEXT CHECK(clean_oid IS NULL OR length(clean_oid) IN (40,64))
);
CREATE TABLE worker_chat_messages (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  attempt_id TEXT NOT NULL REFERENCES worker_chat_attempts(attempt_id),
  request_id TEXT NOT NULL,
  text TEXT NOT NULL CHECK(length(CAST(text AS BLOB)) BETWEEN 1 AND 8192),
  status TEXT NOT NULL CHECK(status IN ('queued','dispatching','replied','undelivered','uncertain','failed')),
  operation_id TEXT UNIQUE REFERENCES worker_runs(operation_id),
  UNIQUE(attempt_id,request_id),
  CHECK(status != 'queued' OR operation_id IS NULL),
  CHECK(status NOT IN ('dispatching','replied','uncertain','failed') OR operation_id IS NOT NULL)
);
CREATE INDEX worker_chat_messages_by_attempt ON worker_chat_messages(attempt_id,seq);
CREATE TABLE worker_chat_finish_requests (
  attempt_id TEXT NOT NULL REFERENCES worker_chat_attempts(attempt_id),
  request_id TEXT NOT NULL,
  PRIMARY KEY(attempt_id,request_id)
);

PRAGMA user_version=13;
COMMIT;
