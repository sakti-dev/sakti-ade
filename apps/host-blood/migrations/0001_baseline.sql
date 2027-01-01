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
    -- During migration a failed record can precede its members, never its commit.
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

CREATE TABLE plan_answer_selections (
    request_id TEXT PRIMARY KEY NOT NULL REFERENCES plan_turns(request_id),
    selection_json TEXT NOT NULL CHECK(json_valid(selection_json) AND json_type(selection_json)='object'),
    configured INTEGER NOT NULL CHECK(configured IN (0,1))
, explicit INTEGER NOT NULL DEFAULT 0
    CHECK(explicit IN (0,1)));

CREATE TABLE plan_index_failures(
            request_id TEXT PRIMARY KEY NOT NULL REFERENCES plan_turns(request_id)
        );

CREATE TABLE plan_turn_selections (
    request_id TEXT PRIMARY KEY NOT NULL REFERENCES plan_turns(request_id),
    requested_selection_json TEXT
        CHECK (requested_selection_json IS NULL OR json_valid(requested_selection_json)),
    effective_selection_json TEXT NOT NULL CHECK (json_valid(effective_selection_json))
) STRICT;

CREATE TABLE plan_turn_projects (
    request_id TEXT NOT NULL REFERENCES plan_turns(request_id),
    ordinal INTEGER NOT NULL,
    project_id TEXT NOT NULL REFERENCES projects(project_id),
    name TEXT NOT NULL,
    commit_id TEXT,
    PRIMARY KEY (request_id, ordinal)
) STRICT;

CREATE TABLE plan_native_checkpoints (
    request_id TEXT PRIMARY KEY REFERENCES plan_turns(request_id),
    checkpoint TEXT NOT NULL
) STRICT;

CREATE TABLE captain_identity (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1), mission_id TEXT NOT NULL UNIQUE,
    permission_mode TEXT NOT NULL DEFAULT 'accept_edits'
        CHECK(permission_mode IN ('ask_for_approval','accept_edits','full_access'))
) STRICT;

CREATE TABLE captain_attempts (
    logical_id TEXT PRIMARY KEY REFERENCES plan_turns(request_id),
    attempt_id TEXT NOT NULL UNIQUE,
    prior_proof TEXT, proof TEXT,
    registry_revision TEXT, inputs_revision TEXT, position TEXT, prior_state TEXT, delivery TEXT,
    checkpoint_revision TEXT, handoffs TEXT NOT NULL DEFAULT '[]',
    project_ids TEXT NOT NULL DEFAULT '[]'
) STRICT;

CREATE TABLE captain_session_position (
    request_id TEXT PRIMARY KEY REFERENCES plan_native_checkpoints(request_id) ON DELETE CASCADE,
    position TEXT NOT NULL, state TEXT NOT NULL
) STRICT;

CREATE TABLE captain_handoff_reservations (
    notification_id TEXT PRIMARY KEY, logical_id TEXT NOT NULL REFERENCES plan_turns(request_id)
) STRICT;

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

CREATE TABLE mission_operations (
    request_id TEXT PRIMARY KEY NOT NULL,
    operation TEXT NOT NULL,
    target TEXT NOT NULL,
    payload TEXT NOT NULL,
    result_id TEXT NOT NULL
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
 reply TEXT NOT NULL DEFAULT '' CHECK(length(CAST(reply AS BLOB)) <= 16777216),
 error TEXT,
 cancel_requested INTEGER NOT NULL DEFAULT 0 CHECK(cancel_requested IN (0,1)),
 dispatch_evidence TEXT CHECK(dispatch_evidence IN ('not_dispatched','dispatched')),
 CHECK((state IN ('queued','running','completed')) = (error IS NULL)),
 CHECK(state != 'cancelled' OR error = 'user_cancelled'),
 CHECK(state != 'interrupted' OR error = 'host_interrupted')
);

CREATE TABLE specify_revisions(
 mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
 revision INTEGER NOT NULL CHECK(revision BETWEEN 1 AND 4294967295),
 origin TEXT NOT NULL CHECK(origin IN ('leader','user')),
 source_turn_id TEXT UNIQUE REFERENCES specify_turns(turn_id),
 content TEXT NOT NULL CHECK(length(CAST(content AS BLOB)) <= 16777216),
 PRIMARY KEY(mission_id, revision),
 CHECK((origin='leader')=(source_turn_id IS NOT NULL))
);

CREATE TABLE specify_approvals(
 mission_id TEXT NOT NULL,
 revision INTEGER NOT NULL,
 PRIMARY KEY(mission_id,revision),
 FOREIGN KEY(mission_id,revision) REFERENCES specify_revisions(mission_id,revision)
);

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

CREATE TABLE orchestration_submissions(
 mission_id TEXT NOT NULL,
 submission_id TEXT NOT NULL,
 revision INTEGER NOT NULL,
 payload TEXT NOT NULL CHECK(length(CAST(payload AS BLOB)) <= 131072),
 PRIMARY KEY(mission_id, submission_id, revision),
 FOREIGN KEY(mission_id, revision) REFERENCES specify_revisions(mission_id, revision)
);

CREATE TABLE orchestration_approvals(
 mission_id TEXT PRIMARY KEY NOT NULL,
 submission_id TEXT NOT NULL,
 revision INTEGER NOT NULL,
 mode TEXT NOT NULL CHECK(mode IN ('seq','dag','max')),
 request_id TEXT NOT NULL UNIQUE,
 FOREIGN KEY(mission_id, submission_id, revision)
   REFERENCES orchestration_submissions(mission_id, submission_id, revision)
);

CREATE TABLE orchestration_handoffs(
 build_id TEXT NOT NULL REFERENCES build_authorizations(build_id),
 step_id TEXT NOT NULL,
 payload TEXT NOT NULL,
 PRIMARY KEY(build_id, step_id)
);

CREATE TABLE orchestration_todos(
 build_id TEXT NOT NULL,
 step_id TEXT NOT NULL,
 items TEXT NOT NULL,
 PRIMARY KEY(build_id, step_id),
 FOREIGN KEY(build_id, step_id) REFERENCES orchestration_handoffs(build_id, step_id)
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
    verification_check_sha256 TEXT CHECK(length(verification_check_sha256)=64),
    CHECK ((state IN ('failed','interrupted')) = (error IS NOT NULL))
);

CREATE TABLE build_members (
    build_id TEXT NOT NULL REFERENCES build_authorizations(build_id),
    project_id TEXT NOT NULL,
    base_branch TEXT NOT NULL,
    base_commit TEXT NOT NULL,
    branch TEXT NOT NULL,
    location TEXT NOT NULL,
    directory_id TEXT,
    path TEXT,
    state TEXT NOT NULL CHECK (state IN ('pending','creating','ready','failed','needs_attention')),
    error TEXT,
    CHECK ((state IN ('failed','needs_attention')) = (error IS NOT NULL)),
    CHECK (state != 'ready' OR (directory_id IS NOT NULL AND path IS NOT NULL)),
    PRIMARY KEY (build_id,project_id)
);

CREATE TABLE build_operations (
    request_id TEXT PRIMARY KEY NOT NULL,
    build_id TEXT NOT NULL REFERENCES build_authorizations(build_id),
    kind TEXT NOT NULL CHECK (kind IN ('approve','retry')),
    payload TEXT NOT NULL
);

CREATE TABLE build_admissions (
    build_id TEXT PRIMARY KEY NOT NULL REFERENCES build_authorizations(build_id),
    project_id TEXT NOT NULL,
    deliverable TEXT NOT NULL,
    base_commit TEXT NOT NULL CHECK (length(base_commit) IN (40,64))
);

CREATE TABLE work_slices (
    sequence INTEGER PRIMARY KEY,
    build_id TEXT NOT NULL UNIQUE REFERENCES build_authorizations(build_id),
    slice_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN
        ('queued','running','awaiting_integration','failed','interrupted')),
    attempt_id TEXT,
    error_code TEXT,
    diff_paths TEXT,
    diff_patch TEXT,
    created_ms INTEGER NOT NULL,
    updated_ms INTEGER NOT NULL,
    CHECK((state='queued') = (attempt_id IS NULL)),
    CHECK((state='awaiting_integration') = (diff_patch IS NOT NULL)),
    CHECK(state NOT IN ('failed','interrupted') OR error_code IS NOT NULL)
);

CREATE TABLE work_slice_attempts (
    attempt_id TEXT PRIMARY KEY,
    build_id TEXT NOT NULL REFERENCES work_slices(build_id),
    slice_id TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('active','finished','failed','interrupted')),
    started_ms INTEGER NOT NULL,
    ended_ms INTEGER,
    CHECK((state='active') = (ended_ms IS NULL))
);

CREATE INDEX work_slice_attempts_by_build
    ON work_slice_attempts(build_id);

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

CREATE TABLE slice_cursor (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    last_mission TEXT REFERENCES mission_approvals(mission_id)
);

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
    output TEXT NOT NULL DEFAULT '' CHECK(length(CAST(output AS BLOB))<=16777216),
    UNIQUE(attempt_id,generation)
);

CREATE TABLE worker_permissions (
    permission_id TEXT PRIMARY KEY,
    attempt_id TEXT NOT NULL REFERENCES worker_control(attempt_id),
    operation_id TEXT NOT NULL UNIQUE REFERENCES worker_runs(operation_id),
    summary TEXT NOT NULL CHECK(length(CAST(summary AS BLOB)) BETWEEN 1 AND 1024),
    decision TEXT CHECK(decision IN ('allow','deny')),
    applied_by TEXT UNIQUE REFERENCES worker_runs(operation_id)
);

CREATE TABLE worker_user_pauses (
    attempt_id TEXT PRIMARY KEY REFERENCES worker_control(attempt_id)
);

CREATE TABLE worker_message_models (
    seq INTEGER PRIMARY KEY REFERENCES worker_chat_messages(seq),
    requested TEXT,
    selection TEXT NOT NULL
);

CREATE TABLE worker_operation_models (
    operation_id TEXT PRIMARY KEY REFERENCES worker_runs(operation_id),
    selection TEXT NOT NULL,
    previous TEXT NOT NULL,
    session_epoch TEXT REFERENCES worker_runs(operation_id)
);

CREATE TABLE worker_stop_boundaries (
    operation_id TEXT PRIMARY KEY REFERENCES worker_runs(operation_id),
    clean_oid TEXT NOT NULL CHECK(length(clean_oid) IN (40,64))
);

CREATE TABLE worker_leader_notices (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT,
    event_id TEXT NOT NULL UNIQUE,
    attempt_id TEXT NOT NULL REFERENCES worker_control(attempt_id),
    kind TEXT NOT NULL CHECK(kind IN ('worker_blocked','worker_help_requested')),
    state TEXT NOT NULL DEFAULT 'queued' CHECK(state IN ('queued','dispatching','handled','uncertain','unavailable')),
    UNIQUE(attempt_id,kind)
);

CREATE TABLE worker_handoffs (
    attempt_id TEXT PRIMARY KEY REFERENCES lifecycle_worker_attempts(attempt_id),
    slice_json TEXT NOT NULL,
    specification_json TEXT NOT NULL,
    requirements_json TEXT NOT NULL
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
    partial_text TEXT NOT NULL DEFAULT '' CHECK(length(CAST(partial_text AS BLOB))<=16777216),
    error_code TEXT,
    dispatch TEXT CHECK(dispatch IN ('not_dispatched','dispatched')),
    CHECK((state IN ('failed','interrupted'))=(error_code IS NOT NULL))
);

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

CREATE TABLE worker_chat_finish_requests (
  attempt_id TEXT NOT NULL REFERENCES worker_chat_attempts(attempt_id),
  request_id TEXT NOT NULL,
  PRIMARY KEY(attempt_id,request_id)
);

CREATE TABLE worker_recovery_notices (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  notice_id TEXT NOT NULL UNIQUE,
  attempt_id TEXT NOT NULL UNIQUE REFERENCES lifecycle_worker_attempts(attempt_id),
  worker_version INTEGER NOT NULL CHECK(worker_version >= 1),
  phase_version INTEGER NOT NULL CHECK(phase_version >= 1),
  error_code TEXT NOT NULL CHECK(error_code IN ('dirty_worktree','reply_too_large','protocol_error')),
  state TEXT NOT NULL CHECK(state IN ('queued','dispatching','ready','stale','unavailable')),
  advice_json TEXT,
  CHECK((state = 'ready') = (advice_json IS NOT NULL))
);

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

CREATE TABLE worker_native_boundaries (
    attempt_id TEXT NOT NULL,
    operation_id TEXT NOT NULL PRIMARY KEY,
    generation INTEGER NOT NULL,
    clean_oid TEXT NOT NULL CHECK(length(clean_oid) IN (40,64)),
    UNIQUE(attempt_id,generation),
    FOREIGN KEY(attempt_id,operation_id,generation)
        REFERENCES worker_native_dispatches(attempt_id,operation_id,generation)
);

CREATE TABLE worker_native_missing (
    previous_operation TEXT NOT NULL PRIMARY KEY REFERENCES worker_native_boundaries(operation_id),
    attempt_id TEXT NOT NULL,
    operation_id TEXT NOT NULL UNIQUE,
    generation INTEGER NOT NULL,
    FOREIGN KEY(attempt_id,operation_id,generation)
        REFERENCES worker_runs(attempt_id,operation_id,generation)
);

CREATE TABLE specify_revision_references (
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

CREATE TABLE mission_permission_modes (
    mission_id TEXT PRIMARY KEY REFERENCES mission_approvals(mission_id),
    mode TEXT NOT NULL CHECK(mode IN ('ask_for_approval','accept_edits','full_access'))
);

CREATE TABLE mission_permission_overrides (
    mission_id TEXT PRIMARY KEY REFERENCES mission_approvals(mission_id),
    mode TEXT NOT NULL CHECK(mode IN ('ask_for_approval','accept_edits','full_access'))
);

CREATE TABLE mission_preparations (
            request_id TEXT PRIMARY KEY REFERENCES plan_turns(request_id),
            state TEXT NOT NULL CHECK(state IN ('skipped','running','done','failed'))
        );

CREATE TABLE project_onboarding (
    project_id TEXT PRIMARY KEY REFERENCES projects(project_id),
    document TEXT NOT NULL
);

CREATE TABLE onboarding_missions (
    sequence INTEGER PRIMARY KEY,
    mission_id TEXT NOT NULL UNIQUE,
    project_id TEXT NOT NULL UNIQUE REFERENCES projects(project_id)
);

CREATE TABLE blood_onboarding (
    mission_id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT UNIQUE NOT NULL REFERENCES projects(project_id),
    session_json TEXT NOT NULL CHECK(json_valid(session_json)),
    review_json TEXT CHECK(review_json IS NULL OR json_valid(review_json)),
    confirmed INTEGER NOT NULL DEFAULT 0 CHECK(confirmed IN (0, 1))
) STRICT;

CREATE TABLE blood_onboarding_managed (
    mission_id TEXT PRIMARY KEY NOT NULL REFERENCES blood_onboarding(mission_id),
    draft_json TEXT CHECK(draft_json IS NULL OR json_valid(draft_json)),
    completion_json TEXT CHECK(completion_json IS NULL OR json_valid(completion_json)),
    phase TEXT NOT NULL DEFAULT 'discussing'
        CHECK(phase IN ('running','discussing','ready','failed','done','cancelled'))
) STRICT;

CREATE TABLE workspace_recovery_requests (
    request_id TEXT PRIMARY KEY, targets TEXT NOT NULL
) STRICT;

CREATE TABLE workspace_recovery_results (
    request_id TEXT NOT NULL REFERENCES workspace_recovery_requests(request_id),
    mission_id TEXT NOT NULL, attempt_id TEXT NOT NULL,
    outcome TEXT NOT NULL CHECK(outcome IN ('resumed','stale','blocked')), reason TEXT,
    PRIMARY KEY(request_id,mission_id)
) STRICT;

CREATE TABLE worker_workspace_targets(
    build_id TEXT NOT NULL, slice_id TEXT NOT NULL, target TEXT NOT NULL UNIQUE,
    PRIMARY KEY(build_id,slice_id)
) STRICT;

CREATE TABLE worker_workspace_seals(
    operation_id TEXT PRIMARY KEY REFERENCES worker_runs(operation_id),
    authority TEXT NOT NULL, round INTEGER NOT NULL, phase_version INTEGER NOT NULL,
    offered INTEGER NOT NULL DEFAULT 0 CHECK(offered IN(0,1)), skills TEXT
) STRICT;

CREATE TABLE worker_workspace_claims(
    prior TEXT PRIMARY KEY REFERENCES worker_runs(operation_id),
    successor TEXT NOT NULL UNIQUE REFERENCES worker_runs(operation_id),
    target TEXT NOT NULL REFERENCES worker_workspace_targets(target),
    request_id TEXT NOT NULL REFERENCES workspace_recovery_requests(request_id),
    round INTEGER NOT NULL, phase_version INTEGER NOT NULL
) STRICT;

CREATE TABLE assessment_sessions (
    id TEXT PRIMARY KEY, parent TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL CHECK(kind IN ('worker','merge')), mission TEXT NOT NULL,
    seal TEXT NOT NULL, selection TEXT NOT NULL CHECK(json_valid(selection)), cwd_identity TEXT NOT NULL,
    active TEXT NOT NULL UNIQUE
) STRICT;

CREATE TABLE assessment_attempts (
    id TEXT PRIMARY KEY, session TEXT NOT NULL REFERENCES assessment_sessions(id),
    previous TEXT UNIQUE REFERENCES assessment_attempts(id),
    state TEXT NOT NULL CHECK(state IN ('reserved','running','interrupted','unknown','closed','cancelled','completed')),
    witness TEXT CHECK(witness IS NULL OR json_valid(witness)), partial TEXT NOT NULL DEFAULT '',
    submission TEXT CHECK(submission IS NULL OR json_valid(submission)),
    checkpoint TEXT, position TEXT, continuity TEXT
) STRICT;

CREATE TABLE assessment_advisories (
    parent TEXT PRIMARY KEY REFERENCES assessment_sessions(parent),
    attempt TEXT NOT NULL UNIQUE REFERENCES assessment_attempts(id), result TEXT NOT NULL CHECK(json_valid(result))
) STRICT;

CREATE TABLE leader_build_recovery (
    turn_id TEXT PRIMARY KEY REFERENCES specify_turns(turn_id),
    build_id TEXT NOT NULL REFERENCES build_authorizations(build_id),
    operation_count INTEGER NOT NULL
);

CREATE TABLE toolkit_plan_decisions (
    request_id TEXT PRIMARY KEY NOT NULL REFERENCES plan_turns(request_id),
    proposal TEXT NOT NULL CHECK(length(CAST(proposal AS BLOB)) BETWEEN 1 AND 65536)
);

CREATE TABLE toolkit_build_requests (
    mission_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    turn_id TEXT UNIQUE NOT NULL REFERENCES specify_turns(turn_id),
    PRIMARY KEY(mission_id, revision),
    FOREIGN KEY(mission_id, revision) REFERENCES specify_revisions(mission_id, revision)
);

CREATE TABLE chat_stream_events(
    scope TEXT NOT NULL,
    conversation TEXT NOT NULL,
    turn TEXT NOT NULL,
    seq INTEGER NOT NULL,
    last_seq INTEGER NOT NULL,
    envelope TEXT NOT NULL,
    PRIMARY KEY(scope,conversation,seq)
);

CREATE TABLE toolkit_slice_changes (
    build_id TEXT NOT NULL, slice_id TEXT NOT NULL,
    action TEXT NOT NULL CHECK(action IN ('cancel','split')),
    round INTEGER NOT NULL CHECK(round>=1),
    replacements TEXT CHECK((action='split')=(replacements IS NOT NULL)),
    PRIMARY KEY(build_id,slice_id)
);

CREATE TABLE toolkit_receipts (
    operation_id TEXT NOT NULL, tool TEXT NOT NULL, arguments TEXT NOT NULL,
    outcome TEXT NOT NULL, PRIMARY KEY(operation_id,tool,arguments)
);

CREATE TABLE toolkit_worker_reports (
    operation_id TEXT PRIMARY KEY REFERENCES worker_runs(operation_id),
    attempt_id TEXT NOT NULL REFERENCES lifecycle_worker_attempts(attempt_id),
    report TEXT NOT NULL
);

CREATE TABLE toolkit_worker_todos (
    attempt_id TEXT PRIMARY KEY REFERENCES lifecycle_worker_attempts(attempt_id),
    operation_id TEXT NOT NULL REFERENCES worker_runs(operation_id), items TEXT NOT NULL
);

CREATE TABLE toolkit_leader_turns (
    seq INTEGER PRIMARY KEY, turn_id TEXT NOT NULL UNIQUE,
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    build_id TEXT NOT NULL REFERENCES lifecycle_state(build_id), round INTEGER NOT NULL,
    source_operation TEXT NOT NULL REFERENCES worker_runs(operation_id),
    attempt_id TEXT NOT NULL REFERENCES lifecycle_worker_attempts(attempt_id),
    message TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('queued','running','completed','blocked','interrupted')),
    error_code TEXT
);

CREATE TABLE toolkit_explorations (
    exploration_id TEXT PRIMARY KEY, operation_id TEXT NOT NULL,
    mission_id TEXT REFERENCES mission_approvals(mission_id),
    arguments TEXT NOT NULL, findings TEXT NOT NULL, UNIQUE(operation_id,arguments)
);

CREATE TABLE work_slice_takeovers (
    build_id TEXT NOT NULL,
    slice_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL UNIQUE,
    prior_version INTEGER NOT NULL CHECK(prior_version >= 1),
    fenced_version INTEGER NOT NULL CHECK(fenced_version > prior_version),
    owner_kind TEXT NOT NULL DEFAULT 'leader' CHECK(owner_kind = 'leader'),
    reason TEXT NOT NULL CHECK(length(trim(reason)) > 0 AND length(CAST(reason AS BLOB)) <= 1024),
    state TEXT NOT NULL DEFAULT 'active' CHECK(state IN ('active', 'completed', 'cancelled')),
    summary TEXT CHECK(summary IS NULL OR (length(trim(summary)) > 0 AND length(CAST(summary AS BLOB)) <= 4096)),
    checks_json TEXT CHECK(checks_json IS NULL OR length(CAST(checks_json AS BLOB)) <= 16384),
    result_commit TEXT CHECK(result_commit IS NULL OR length(result_commit) IN (40, 64)),
    PRIMARY KEY(build_id, slice_id),
    FOREIGN KEY(attempt_id, build_id, slice_id, project_id)
        REFERENCES lifecycle_worker_attempts(attempt_id, build_id, slice_id, project_id)
);

CREATE TABLE agent_role_preferences (
    role TEXT PRIMARY KEY NOT NULL CHECK(role IN ('plan','verify')),
    selection_json TEXT NOT NULL CHECK(json_valid(selection_json) AND json_type(selection_json)='object')
);

CREATE TABLE verify_reviewer_bindings (
    run_id TEXT PRIMARY KEY NOT NULL REFERENCES verify_runs(run_id),
    selection_json TEXT NOT NULL CHECK(json_valid(selection_json) AND json_type(selection_json)='object')
);

CREATE TABLE agents_disabled (
    agent_id TEXT NOT NULL PRIMARY KEY
) STRICT;

CREATE TABLE agent_model_preferences (
    agent_id TEXT PRIMARY KEY,
    document TEXT NOT NULL CHECK (json_valid(document))
) STRICT;

CREATE TABLE managed_skills (
    id TEXT PRIMARY KEY NOT NULL,
    source TEXT NOT NULL,
    slug TEXT NOT NULL,
    name TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
    UNIQUE (source, slug)
);

CREATE TABLE local_skill_enablement (
    id TEXT PRIMARY KEY NOT NULL
);

CREATE TABLE verify_check_receipts (
    run_id TEXT PRIMARY KEY REFERENCES verify_runs(run_id),
    receipt_json TEXT NOT NULL
);

CREATE TABLE verify_chat_messages (
    ordinal INTEGER PRIMARY KEY,
    run_id TEXT NOT NULL REFERENCES verify_runs(run_id),
    sequence INTEGER NOT NULL CHECK(sequence>0),
    request_id TEXT NOT NULL UNIQUE,
    text TEXT NOT NULL CHECK(length(CAST(text AS BLOB)) BETWEEN 1 AND 8192),
    seal TEXT NOT NULL CHECK(length(seal)=64),
    selection_json TEXT NOT NULL CHECK(json_valid(selection_json)),
    UNIQUE(run_id,sequence)
);

CREATE TABLE verify_chat_attempts (
    id INTEGER PRIMARY KEY,
    run_id TEXT NOT NULL UNIQUE REFERENCES verify_runs(run_id),
    root_run_id TEXT NOT NULL REFERENCES verify_runs(run_id),
    ordinal INTEGER NOT NULL REFERENCES verify_chat_messages(ordinal),
    prior_json TEXT NOT NULL CHECK(json_valid(prior_json)
        AND length(CAST(prior_json AS BLOB)) BETWEEN 1 AND 32768),
    CHECK(run_id<>root_run_id)
);

CREATE TABLE verify_native_attempts (
    run_id TEXT PRIMARY KEY REFERENCES verify_runs(run_id),
    review_id TEXT NOT NULL REFERENCES verify_inputs(review_id),
    seal TEXT NOT NULL, selection TEXT NOT NULL, prompt_revision TEXT NOT NULL CHECK(length(prompt_revision)=64),
    position TEXT NOT NULL CHECK(json_valid(position)),
    boundary TEXT REFERENCES verify_runs(run_id),
    check_json TEXT CHECK(check_json IS NULL OR json_valid(check_json)),
    witness TEXT CHECK(witness IS NULL OR json_valid(witness)),
    checkpoint TEXT CHECK(checkpoint IS NULL OR json_valid(checkpoint)),
    continuity TEXT CHECK(continuity IS NULL OR json_valid(continuity)),
    CHECK (witness IS NULL OR checkpoint IS NULL),
    CHECK ((checkpoint IS NULL) = (continuity IS NULL))
) STRICT;

CREATE TABLE verify_native_successors (
    prior TEXT PRIMARY KEY REFERENCES verify_runs(run_id),
    successor TEXT NOT NULL UNIQUE REFERENCES verify_runs(run_id),
    root_run_id TEXT NOT NULL REFERENCES verify_runs(run_id)
) STRICT;

CREATE TABLE worker_native_timeout_recoveries (
    operation_id TEXT PRIMARY KEY REFERENCES worker_native_dispatches(operation_id),
    clean_oid TEXT NOT NULL CHECK(length(clean_oid) IN (40,64))
);

CREATE TABLE worker_activity_runs (
    operation_id TEXT PRIMARY KEY REFERENCES worker_runs(operation_id) ON DELETE CASCADE,
    started_ms INTEGER NOT NULL CHECK(started_ms >= 0),
    ended_ms INTEGER CHECK(ended_ms >= started_ms)
) STRICT;

CREATE TABLE worker_activity_tools (
    operation_id TEXT NOT NULL REFERENCES worker_activity_runs(operation_id) ON DELETE CASCADE,
    ordinal INTEGER NOT NULL CHECK(ordinal BETWEEN 1 AND 512),
    kind TEXT NOT NULL CHECK(kind IN ('read','edit','write','search','command','other')),
    path TEXT CHECK(path IS NULL OR length(CAST(path AS BLOB)) BETWEEN 1 AND 256),
    status TEXT NOT NULL CHECK(status IN ('running','completed','failed')),
    PRIMARY KEY(operation_id, ordinal)
) STRICT;

CREATE TABLE leader_adjustment_messages (
    turn_id TEXT PRIMARY KEY REFERENCES specify_turns(turn_id),
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    conversation_id TEXT NOT NULL,
    request_id TEXT NOT NULL UNIQUE REFERENCES specify_operations(request_id),
    build_id TEXT NOT NULL REFERENCES lifecycle_state(build_id),
    revision INTEGER NOT NULL,
    phase TEXT NOT NULL CHECK(phase IN ('build','verify','in_review')),
    round INTEGER NOT NULL,
    version INTEGER NOT NULL,
    review_id TEXT
);

CREATE TABLE leader_adjustments (
    turn_id TEXT PRIMARY KEY REFERENCES leader_adjustment_messages(turn_id),
    build_id TEXT NOT NULL REFERENCES lifecycle_state(build_id),
    arguments TEXT NOT NULL CHECK(json_valid(arguments) AND length(CAST(arguments AS BLOB))<=16777216),
    bindings TEXT NOT NULL CHECK(json_valid(bindings)),
    expected_version INTEGER NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('holding','applied','approval_required','stale')),
    published_round INTEGER,
    CHECK((state='applied') = (published_round IS NOT NULL))
);

CREATE TABLE leader_adjustment_fences (
    turn_id TEXT NOT NULL REFERENCES leader_adjustments(turn_id),
    slice_id TEXT NOT NULL,
    PRIMARY KEY(turn_id,slice_id)
);

CREATE TABLE conversation_tool_calls (
    scope TEXT NOT NULL CHECK(scope IN ('plan','onboarding','specify','worker','verify','subagent')),
    turn_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL CHECK(ordinal BETWEEN 1 AND 65),
    name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 64),
    started_ms INTEGER NOT NULL CHECK(started_ms >= 0),
    ended_ms INTEGER CHECK(ended_ms >= started_ms),
    failed INTEGER CHECK(failed IN (0,1)),
    kind TEXT CHECK(kind IS NULL OR kind IN ('read','edit','write','search','command','other')),
    path TEXT,
    parent_script_id TEXT,
    project TEXT,
    target_summary TEXT,
    detail_preview TEXT,
    duration_ms INTEGER CHECK(duration_ms IS NULL OR duration_ms >= 0),
    parallel_group TEXT,
    pending_approval INTEGER CHECK(pending_approval IS NULL OR pending_approval IN (0,1)),
    PRIMARY KEY(scope,turn_id,ordinal)
) STRICT;

CREATE TABLE subagent_runs (
    id TEXT PRIMARY KEY,
    parent_scope TEXT NOT NULL,
    parent_id TEXT NOT NULL,
    parent_ordinal INTEGER,
    preset TEXT NOT NULL,
    arguments TEXT NOT NULL,
    title TEXT NOT NULL,
    task TEXT NOT NULL,
    reply TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL CHECK(status IN ('running','completed','failed','interrupted')),
    started_ms INTEGER NOT NULL,
    ended_ms INTEGER,
    result_json TEXT,
    UNIQUE(parent_scope,parent_id,preset,arguments),
    UNIQUE(parent_scope,parent_id,parent_ordinal)
) STRICT;

CREATE TABLE subagent_assignments (
    child_id TEXT PRIMARY KEY REFERENCES subagent_runs(id),
    current_attempt TEXT NOT NULL UNIQUE,
    parent_conversation TEXT NOT NULL,
    parent_stamp TEXT NOT NULL,
    assignment_stamp TEXT NOT NULL,
    policy_stamp TEXT NOT NULL,
    selection_json TEXT NOT NULL CHECK(json_valid(selection_json)),
    mounts TEXT NOT NULL CHECK(json_valid(mounts)),
    cancelled INTEGER NOT NULL DEFAULT 0 CHECK(cancelled IN(0,1))
) STRICT;

CREATE TABLE subagent_attempts (
    attempt_id TEXT PRIMARY KEY,
    child_id TEXT NOT NULL REFERENCES subagent_assignments(child_id),
    prior TEXT UNIQUE REFERENCES subagent_attempts(attempt_id),
    state TEXT NOT NULL CHECK(state IN ('admitted','executing','pre_offer','ambiguous','cancelled','completed')),
    reply TEXT NOT NULL DEFAULT '',
    final_report TEXT,
    blocker TEXT,
    witness TEXT CHECK(witness IS NULL OR json_valid(witness)),
    checkpoint TEXT CHECK(checkpoint IS NULL OR json_valid(checkpoint)),
    position TEXT CHECK(position IS NULL OR json_valid(position)),
    continuity TEXT CHECK(continuity IS NULL OR json_valid(continuity))
) STRICT;

CREATE TABLE codemode_runs (
    script_id TEXT PRIMARY KEY,
    scope TEXT NOT NULL CHECK(scope IN ('plan','onboarding','specify','worker','verify','subagent')),
    conversation_id TEXT NOT NULL,
    turn_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL CHECK(ordinal >= 1),
    code TEXT NOT NULL,
    line_count INTEGER NOT NULL CHECK(line_count >= 0),
    status TEXT NOT NULL CHECK(status IN ('running','completed','failed','timed_out','stalled','aborted','interrupted')),
    console_output TEXT,
    return_preview TEXT,
    error_message TEXT,
    error_line INTEGER CHECK(error_line IS NULL OR error_line >= 1),
    paused_line INTEGER CHECK(paused_line IS NULL OR paused_line >= 1),
    overflow_artifact_id TEXT,
    started_ms INTEGER NOT NULL CHECK(started_ms >= 0),
    ended_ms INTEGER CHECK(ended_ms IS NULL OR ended_ms >= started_ms)
) STRICT;

CREATE TABLE proposal_explore_reports (
    proposal_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    worker_id TEXT NOT NULL REFERENCES subagent_runs(id),
    attempt_id TEXT NOT NULL REFERENCES subagent_attempts(attempt_id),
    PRIMARY KEY(proposal_id,revision,worker_id),
    FOREIGN KEY(proposal_id,revision) REFERENCES mission_revisions(proposal_id,revision)
) STRICT;

CREATE TABLE mission_explore_reports (
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    worker_id TEXT NOT NULL REFERENCES subagent_runs(id),
    attempt_id TEXT NOT NULL REFERENCES subagent_attempts(attempt_id),
    PRIMARY KEY(mission_id,worker_id)
) STRICT;

CREATE TABLE codemode_store (
    scope TEXT NOT NULL CHECK(scope IN ('plan','onboarding','specify','worker','verify','subagent')),
    conversation_id TEXT NOT NULL,
    key TEXT NOT NULL CHECK(length(key) >= 1),
    value_json TEXT NOT NULL,
    updated_ms INTEGER NOT NULL CHECK(updated_ms >= 0),
    PRIMARY KEY(scope, conversation_id, key)
) STRICT;

CREATE TABLE codemode_overflow_artifacts (
    artifact_id TEXT PRIMARY KEY,
    scope TEXT NOT NULL CHECK(scope IN ('plan','onboarding','specify','worker','verify','subagent')),
    conversation_id TEXT NOT NULL,
    turn_id TEXT NOT NULL,
    script_id TEXT,
    relative_path TEXT NOT NULL,
    total_bytes INTEGER NOT NULL CHECK(total_bytes >= 0),
    created_ms INTEGER NOT NULL CHECK(created_ms >= 0)
) STRICT;

CREATE TABLE codemode_pending_approvals (
    approval_id TEXT PRIMARY KEY,
    scope TEXT NOT NULL CHECK(scope IN ('plan','onboarding','specify','worker','verify','subagent')),
    conversation_id TEXT NOT NULL,
    turn_id TEXT NOT NULL,
    script_id TEXT NOT NULL,
    tool_name TEXT NOT NULL,
    title TEXT NOT NULL,
    summary TEXT NOT NULL,
    project TEXT,
    command TEXT,
    cwd TEXT,
    path TEXT,
    diff_preview TEXT,
    paused_line INTEGER CHECK(paused_line IS NULL OR paused_line >= 1),
    current_mode TEXT,
    can_switch_mode INTEGER NOT NULL CHECK(can_switch_mode IN (0,1)),
    status TEXT NOT NULL CHECK(status IN ('pending','approved','denied','mode_switched','interrupted')),
    decision_note TEXT,
    switched_mode TEXT,
    created_ms INTEGER NOT NULL CHECK(created_ms >= 0),
    resolved_ms INTEGER CHECK(resolved_ms IS NULL OR resolved_ms >= created_ms)
) STRICT;

CREATE TABLE project_onboarding_notifications (
    notification_id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL,
    project_name TEXT NOT NULL,
    root_path TEXT NOT NULL,
    branch TEXT NOT NULL,
    commit_oid TEXT NOT NULL,
    summary TEXT NOT NULL,
    captain_handoff TEXT NOT NULL CHECK(length(captain_handoff) BETWEEN 1 AND 16384
        AND length(CAST(captain_handoff AS BLOB)) <= 16384),
    changed_files_json TEXT NOT NULL,
    scripts_json TEXT NOT NULL,
    workflow_skills_json TEXT NOT NULL,
    created_ms INTEGER NOT NULL CHECK(created_ms >= 0),
    delivered_ms INTEGER CHECK(delivered_ms IS NULL OR delivered_ms >= created_ms)
) STRICT;

CREATE TABLE codemode_bash_output (
    id TEXT PRIMARY KEY,
    scope TEXT NOT NULL CHECK(scope IN ('plan','onboarding','specify','worker','verify','subagent')),
    conversation_id TEXT NOT NULL,
    turn_id TEXT NOT NULL,
    script_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL CHECK(ordinal > 0),
    project_id TEXT NOT NULL,
    root_path BLOB NOT NULL,
    cwd_path BLOB NOT NULL,
    root_identity BLOB NOT NULL,
    cwd_identity BLOB NOT NULL,
    file_identity BLOB NOT NULL,
    command TEXT NOT NULL CHECK(length(CAST(command AS BLOB)) BETWEEN 1 AND 16384),
    state TEXT NOT NULL CHECK(state IN ('writing','completed','timed_out','interrupted')),
    exit_code INTEGER,
    total_bytes INTEGER NOT NULL DEFAULT 0 CHECK(total_bytes BETWEEN 0 AND 2097152),
    truncated INTEGER NOT NULL DEFAULT 0 CHECK(truncated IN (0,1)),
    started_ms INTEGER NOT NULL,
    ended_ms INTEGER,
    CHECK ((state='writing')=(ended_ms IS NULL)),
    CHECK (ended_ms IS NULL OR ended_ms >= started_ms),
    UNIQUE(scope,conversation_id,turn_id,script_id,ordinal)
) STRICT;

CREATE TABLE dispatch_retries (
    seq INTEGER PRIMARY KEY,
    retry_id TEXT NOT NULL UNIQUE,
    scope TEXT NOT NULL CHECK(scope IN ('plan','onboarding','specify','worker','verify','subagent')),
    conversation TEXT NOT NULL,
    logical_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL,
    attempt_number INTEGER NOT NULL CHECK(attempt_number BETWEEN 2 AND 4),
    not_before_ms INTEGER NOT NULL CHECK(not_before_ms >= 0),
    state TEXT NOT NULL CHECK(state IN ('scheduled','claimed','parked','settled')),
    outcome TEXT CHECK(outcome IN ('succeeded','abandoned','cancelled','exhausted')),
    claim_owner TEXT,
    claim_expires_ms INTEGER,
    failure_code TEXT NOT NULL CHECK(length(CAST(failure_code AS BLOB)) BETWEEN 1 AND 64),
    updated_ms INTEGER NOT NULL CHECK(updated_ms >= 0),
    CHECK((state = 'claimed') = (claim_owner IS NOT NULL AND claim_expires_ms IS NOT NULL)),
    CHECK((state = 'settled') = (outcome IS NOT NULL)),
    UNIQUE(scope, logical_id)
) STRICT;

CREATE TABLE conversation_context_inputs (
    ordinal INTEGER PRIMARY KEY,
    operation_id TEXT NOT NULL,
    purpose TEXT NOT NULL,
    captured_ms INTEGER NOT NULL,
    selection TEXT NOT NULL CHECK(json_valid(selection)),
    effective_model TEXT,
    instructions TEXT,
    input TEXT CHECK(input IS NULL OR json_valid(input)),
    usage TEXT CHECK(usage IS NULL OR json_valid(usage))
) STRICT;

CREATE TABLE conversation_context_tools (
    ordinal INTEGER PRIMARY KEY,
    input_ordinal INTEGER NOT NULL REFERENCES conversation_context_inputs(ordinal) ON DELETE CASCADE,
    tool TEXT NOT NULL,
    started_ms INTEGER NOT NULL,
    ended_ms INTEGER,
    arguments TEXT CHECK(arguments IS NULL OR json_valid(arguments)),
    result TEXT CHECK(result IS NULL OR json_valid(result)),
    status TEXT NOT NULL CHECK(status IN ('running', 'completed', 'failed', 'interrupted'))
) STRICT;

CREATE TABLE conversation_context_delivery (
    input_ordinal INTEGER PRIMARY KEY REFERENCES conversation_context_inputs(ordinal) ON DELETE CASCADE,
    instruction_delivery TEXT NOT NULL CHECK(instruction_delivery IN ('native','fallback_initial','fallback_refresh','retained')),
    instruction_refresh_reason TEXT CHECK(instruction_refresh_reason IN ('instructions_changed','compaction_event','context_drop')),
    session_transition TEXT NOT NULL CHECK(session_transition IN ('started','replacement','continued'))
) STRICT;

CREATE TABLE context_raw_operations (
  operation_id TEXT PRIMARY KEY, runtime TEXT NOT NULL CHECK(runtime IN ('pi','codex','mistral-vibe')),
  closed INTEGER NOT NULL DEFAULT 0 CHECK(closed IN (0,1))
) STRICT;

CREATE TABLE context_raw_events (
  operation_id TEXT NOT NULL REFERENCES context_raw_operations(operation_id),
  seq INTEGER NOT NULL CHECK(seq BETWEEN 1 AND 4096),
  event TEXT NOT NULL CHECK(json_valid(event)), PRIMARY KEY(operation_id,seq)
) STRICT;

CREATE TABLE leader_session_turns (
    turn_id TEXT PRIMARY KEY REFERENCES specify_turns(turn_id),
    seal TEXT NOT NULL CHECK(json_valid(seal)),
    checkpoint TEXT CHECK(checkpoint IS NULL OR json_valid(checkpoint)),
    position TEXT CHECK(position IS NULL OR json_valid(position)),
    continuity TEXT CHECK(continuity IS NULL OR json_valid(continuity)),
    witness TEXT CHECK(witness IS NULL OR json_valid(witness))
) STRICT;

CREATE TABLE leader_recovery_successors (
    prior TEXT PRIMARY KEY REFERENCES specify_turns(turn_id),
    successor TEXT NOT NULL UNIQUE REFERENCES specify_turns(turn_id)
) STRICT;

CREATE UNIQUE INDEX only_one_running ON plan_turns(status) WHERE status='running';

CREATE UNIQUE INDEX mission_one_active_attempt ON mission_attempts(mission_id) WHERE state IN ('queued','running');

CREATE INDEX mission_attempt_history ON mission_attempts(mission_id, sequence);

CREATE INDEX mission_queued_attempts ON mission_attempts(sequence) WHERE state='queued';

CREATE UNIQUE INDEX specify_one_active ON specify_turns(mission_id) WHERE state IN ('queued','running');

CREATE INDEX specify_transcript ON specify_turns(mission_id,seq);

CREATE INDEX specify_queue ON specify_turns(seq) WHERE state='queued';

CREATE INDEX build_pending ON build_authorizations(state);

CREATE UNIQUE INDEX mission_diff_one_active
    ON mission_diff_incidents(mission_id, project_id) WHERE active=1;

CREATE INDEX mission_diff_history
    ON mission_diff_incidents(mission_id, project_id, sequence);

CREATE UNIQUE INDEX worker_one_unreaped ON worker_runs(attempt_id) WHERE reaped=0;

CREATE UNIQUE INDEX wi_project_owner ON wi_operations(project_id)
    WHERE state IN ('checking','applying','recovering');

CREATE INDEX wi_history ON wi_operations(attempt_id,seq);

CREATE INDEX wi_delivery_queue ON wi_delivery(state,seq);

CREATE UNIQUE INDEX verify_one_live ON verify_runs(review_id)
    WHERE state IN ('queued','running');

CREATE INDEX verify_history ON verify_runs(review_id,seq);

CREATE UNIQUE INDEX mission_merge_owner ON mission_merge_operations(build_id)
    WHERE state IN ('queued','running','recovering');

CREATE UNIQUE INDEX worker_action_live ON worker_action_requests(attempt_id)
    WHERE disposition='open';

CREATE INDEX worker_actions_by_run ON worker_action_requests(operation_id);

CREATE INDEX worker_chat_messages_by_attempt ON worker_chat_messages(attempt_id,seq);

CREATE UNIQUE INDEX worker_native_run_key ON worker_runs(attempt_id,operation_id,generation);

CREATE UNIQUE INDEX worker_native_owner ON worker_native_dispatches(adapter,native_id)
    WHERE origin IS NULL OR origin='transcript_rebuild';

CREATE UNIQUE INDEX workspace_recovery_claim
    ON workspace_recovery_results(mission_id,attempt_id) WHERE outcome='resumed';

CREATE INDEX chat_stream_events_turn
    ON chat_stream_events(scope,conversation,turn,seq);

CREATE INDEX toolkit_turn_queue ON toolkit_leader_turns(state,seq);

CREATE INDEX verify_chat_history ON verify_chat_attempts(ordinal,id);

CREATE UNIQUE INDEX leader_adjustment_one_hold ON leader_adjustments(build_id)
    WHERE state IN ('holding','approval_required','stale');

CREATE INDEX subagent_attempts_history ON subagent_attempts(child_id);

CREATE INDEX codemode_runs_by_scope
    ON codemode_runs(scope, turn_id, ordinal);

CREATE INDEX codemode_pending_approvals_by_scope
    ON codemode_pending_approvals(scope, turn_id, status);

CREATE INDEX project_onboarding_notifications_by_delivered_ms
    ON project_onboarding_notifications(delivered_ms, created_ms);

CREATE INDEX dispatch_retries_by_due
    ON dispatch_retries(state, not_before_ms, seq);

CREATE INDEX dispatch_retries_by_conversation
    ON dispatch_retries(scope, conversation, seq);

CREATE INDEX conversation_context_operation
    ON conversation_context_inputs(operation_id, ordinal);

CREATE INDEX conversation_context_tool_history
    ON conversation_context_tools(input_ordinal, ordinal);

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
    -- Recheck the accepted declaration, not an approval for another attempt.
    -- Preserve exact legacy provenance. An explicit choice never inherits it.
    AND EXISTS (
        SELECT 1 FROM (
            SELECT j.value AS decl
              FROM slice_generations g, json_each(g.graph,'$.slices') j
             WHERE g.build_id=w.build_id AND g.state='ready'
            UNION ALL
            SELECT j.value
              FROM lifecycle_rework e, json_each(e.graph_json) j
             WHERE e.build_id=w.build_id AND e.round<=s.round
            UNION ALL
            SELECT j.value
              FROM toolkit_slice_changes e, json_each(e.replacements) j
             WHERE e.build_id=w.build_id AND e.round<=s.round AND e.action='split'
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
        SELECT 1 FROM toolkit_slice_changes e WHERE e.build_id=w.build_id AND e.slice_id=w.slice_id
    ) AND NOT EXISTS (
        SELECT 1 FROM lifecycle_integrations i WHERE i.build_id=w.build_id AND i.slice_id=w.slice_id
    );

CREATE TRIGGER slice_terminal BEFORE UPDATE ON slice_generations
WHEN OLD.state!='planning' OR NEW.build_id!=OLD.build_id OR NEW.operation_id!=OLD.operation_id
BEGIN SELECT RAISE(ABORT,'terminal generation'); END;

CREATE TRIGGER mission_merge_step_final BEFORE UPDATE ON mission_merge_steps
WHEN OLD.state NOT IN ('merging','repairing')
BEGIN SELECT RAISE(ABORT,'immutable merge outcome'); END;

CREATE TRIGGER worker_selection_immutable
BEFORE UPDATE OF attempt_id,selection_json ON worker_control
WHEN OLD.attempt_id IS NOT NEW.attempt_id OR OLD.selection_json IS NOT NEW.selection_json
BEGIN
    SELECT RAISE(ABORT,'immutable Worker selection');
END;

CREATE TRIGGER inherit_worker_permission_mode
AFTER INSERT ON lifecycle_state
WHEN NOT EXISTS (SELECT 1 FROM worker_modes WHERE build_id = NEW.build_id)
BEGIN
    INSERT INTO worker_modes(build_id, mode)
    SELECT NEW.build_id, p.mode
    FROM build_authorizations AS b
    JOIN mission_permission_modes AS p USING(mission_id)
    WHERE b.build_id = NEW.build_id;
END;

CREATE TRIGGER workspace_recovery_exact_result
BEFORE INSERT ON workspace_recovery_results
WHEN NOT EXISTS (
    SELECT 1 FROM workspace_recovery_requests q, json_each(q.targets) j
    WHERE q.request_id=NEW.request_id
      AND json_extract(j.value,'$.mission_id')=NEW.mission_id
      AND json_extract(j.value,'$.attempt_id')=NEW.attempt_id
      AND json_extract(j.value,'$.scope') IN ('onboarding','captain','leader','worker','verify','subagent','assessment')
)
OR (NEW.outcome='resumed' AND NEW.reason IS NOT NULL)
OR (NEW.outcome IN ('blocked','stale') AND (NEW.reason IS NULL OR length(trim(NEW.reason))=0))
BEGIN
    SELECT RAISE(ABORT,'invalid workspace recovery result');
END;

CREATE TRIGGER worker_workspace_address AFTER INSERT ON lifecycle_current_workers
WHEN NOT EXISTS(SELECT 1 FROM worker_workspace_targets WHERE build_id=NEW.build_id AND slice_id=NEW.slice_id)
BEGIN
    INSERT INTO worker_workspace_targets VALUES(NEW.build_id,NEW.slice_id,
        lower(hex(randomblob(4))||'-'||hex(randomblob(2))||'-4'||substr(hex(randomblob(2)),2)
        ||'-8'||substr(hex(randomblob(2)),2)||'-'||hex(randomblob(6))));
END;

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
    LEFT JOIN worker_chat_messages m ON m.attempt_id=b.attempt_id
      AND m.operation_id=NEW.operation_id AND m.status='dispatching'
    LEFT JOIN worker_native_timeout_recoveries t ON t.operation_id=b.operation_id
    WHERE b.attempt_id=NEW.attempt_id AND b.operation_id=NEW.previous_operation
      AND ((t.operation_id IS NULL AND m.operation_id IS NOT NULL)
        OR (t.clean_oid=b.clean_oid AND NEW.origin='native_resume' AND d.adapter IN ('pi','codex','mistral-vibe')
            AND NOT EXISTS(SELECT 1 FROM worker_chat_attempts a WHERE a.attempt_id=b.attempt_id)))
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
) AND NOT EXISTS (
    SELECT 1 FROM worker_native_timeout_recoveries t
    JOIN worker_native_dispatches d USING(operation_id)
    JOIN worker_runs r USING(attempt_id,operation_id,generation)
    WHERE t.operation_id=NEW.operation_id AND d.attempt_id=NEW.attempt_id
      AND d.generation=NEW.generation AND d.adapter IN ('pi','codex','mistral-vibe') AND d.previous_operation IS NULL
      AND t.clean_oid=NEW.clean_oid AND r.error_code='runtime_timeout'
      AND r.reaped=1 AND r.dispatch='dispatched' AND r.process_group IS NOT NULL
      AND NOT EXISTS(SELECT 1 FROM worker_chat_attempts a WHERE a.attempt_id=NEW.attempt_id)
      AND NOT EXISTS(SELECT 1 FROM worker_runs n WHERE n.attempt_id=r.attempt_id
                    AND n.generation>r.generation)
)
BEGIN SELECT RAISE(ABORT,'invalid native boundary'); END;

PRAGMA user_version = 16;

CREATE TABLE blood_delivery_results (
    build_id TEXT PRIMARY KEY NOT NULL REFERENCES work_slices(build_id),
    attempt_id TEXT NOT NULL REFERENCES work_slice_attempts(attempt_id),
    revision INTEGER NOT NULL CHECK(revision > 0),
    phase TEXT NOT NULL CHECK(phase IN
        ('integrating','integration_blocked','verifying','verify_blocked','changes_requested','in_review')),
    mission_commit TEXT CHECK(length(mission_commit) IN (40,64)),
    result TEXT,
    CHECK((mission_commit IS NULL) = (phase IN ('integrating','integration_blocked'))),
    CHECK((result IS NULL) = (phase IN ('integrating','verifying')))
);

ALTER TABLE blood_delivery_results ADD COLUMN review_id TEXT;
ALTER TABLE blood_delivery_results ADD COLUMN target_branch TEXT;
ALTER TABLE blood_delivery_results ADD COLUMN target_commit TEXT;

CREATE TABLE blood_merge_operations (
    request_id TEXT PRIMARY KEY NOT NULL,
    build_id TEXT NOT NULL REFERENCES blood_delivery_results(build_id),
    review_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    target_branch TEXT NOT NULL,
    target_commit TEXT NOT NULL CHECK(length(target_commit) IN (40,64)),
    mission_commit TEXT NOT NULL CHECK(length(mission_commit) IN (40,64)),
    phase TEXT NOT NULL CHECK(phase IN ('queued','done','stale','blocked')),
    merged_commit TEXT CHECK(merged_commit = mission_commit),
    error_code TEXT,
    CHECK((phase='done') = (merged_commit IS NOT NULL)),
    CHECK((phase IN ('stale','blocked')) = (error_code IS NOT NULL))
);

CREATE UNIQUE INDEX blood_merge_active
    ON blood_merge_operations(build_id) WHERE phase IN ('queued','done');
ALTER TABLE blood_delivery_results ADD COLUMN merge_candidate TEXT CHECK(length(merge_candidate) IN (40,64));
ALTER TABLE blood_delivery_results ADD COLUMN reverify INTEGER NOT NULL DEFAULT 0 CHECK(reverify IN (0,1));
ALTER TABLE blood_merge_operations ADD COLUMN source_mission_commit TEXT CHECK(length(source_mission_commit) IN (40,64));

CREATE TABLE IF NOT EXISTS blood_multi_builds (
    sequence INTEGER PRIMARY KEY,
    build_id TEXT NOT NULL UNIQUE,
    mission_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    request_id TEXT NOT NULL UNIQUE,
    graph_json TEXT NOT NULL,
    created_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS blood_multi_pins (
    build_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL,
    project_id TEXT NOT NULL,
    target_branch TEXT NOT NULL,
    base_commit TEXT NOT NULL,
    tip_commit TEXT NOT NULL,
    PRIMARY KEY(build_id, project_id),
    UNIQUE(build_id, ordinal)
);
CREATE TABLE IF NOT EXISTS blood_multi_slices (
    build_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL,
    slice_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    title TEXT NOT NULL,
    requires_json TEXT NOT NULL,
    reference_ids_json TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN
        ('queued','running','awaiting_integration','integrated','failed','interrupted')),
    attempt_id TEXT,
    base_commit TEXT,
    error_code TEXT,
    diff_paths TEXT,
    diff_patch TEXT,
    created_ms INTEGER NOT NULL,
    updated_ms INTEGER NOT NULL,
    PRIMARY KEY(build_id, slice_id),
    UNIQUE(build_id, ordinal)
);
CREATE TABLE IF NOT EXISTS blood_multi_attempts (
    attempt_id TEXT PRIMARY KEY,
    build_id TEXT NOT NULL,
    slice_id TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('active','finished','failed','interrupted')),
    started_ms INTEGER NOT NULL,
    ended_ms INTEGER,
    CHECK((state='active') = (ended_ms IS NULL))
);
CREATE TABLE IF NOT EXISTS blood_multi_integrations (
    build_id TEXT NOT NULL,
    slice_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    previous_tip TEXT NOT NULL,
    commit_oid TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    PRIMARY KEY(build_id, slice_id)
);
CREATE INDEX IF NOT EXISTS blood_multi_slices_by_state
    ON blood_multi_slices(state);
CREATE INDEX IF NOT EXISTS blood_multi_attempts_by_build
    ON blood_multi_attempts(build_id);

CREATE TABLE IF NOT EXISTS blood_multi_merge_operations (
    request_id TEXT PRIMARY KEY NOT NULL,
    mission_id TEXT NOT NULL,
    build_id TEXT NOT NULL,
    review_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    phase TEXT NOT NULL CHECK(phase IN ('queued','running','done','blocked','stale')),
    pins_json TEXT NOT NULL,
    merged_json TEXT NOT NULL,
    blocked_project TEXT,
    error_code TEXT,
    created_ms INTEGER NOT NULL,
    updated_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS blood_multi_merge_receipts (
    build_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    review_id TEXT NOT NULL,
    target_branch TEXT NOT NULL,
    target_commit TEXT NOT NULL,
    mission_commit TEXT NOT NULL,
    merged_commit TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    PRIMARY KEY(build_id, project_id)
);

CREATE TABLE blood_multi_reviews (
    build_id TEXT PRIMARY KEY NOT NULL REFERENCES blood_multi_builds(build_id),
    phase TEXT NOT NULL CHECK(phase IN ('verifying','in_review','verify_blocked','changes_requested','retry')),
    review_json TEXT
);

CREATE TABLE blood_multi_worker_control (
    attempt_id TEXT PRIMARY KEY NOT NULL,
    build_id TEXT NOT NULL,
    slice_id TEXT NOT NULL,
    mission_id TEXT NOT NULL,
    intent TEXT CHECK(intent IN ('pause','cancel','resume','retry')),
    generation INTEGER NOT NULL DEFAULT 0 CHECK(generation >= 0),
    requeued INTEGER NOT NULL DEFAULT 0 CHECK(requeued IN (0,1)),
    updated_ms INTEGER NOT NULL
);
CREATE TABLE blood_multi_worker_commands (
    mission_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL,
    command TEXT NOT NULL CHECK(command IN ('pause','resume','cancel','retry')),
    created_ms INTEGER NOT NULL,
    PRIMARY KEY(mission_id, request_id)
);

CREATE TABLE blood_multi_permission_modes (
    sequence INTEGER PRIMARY KEY,
    mission_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    mode TEXT NOT NULL CHECK(mode IN ('ask_for_approval','accept_edits','full_access')),
    created_ms INTEGER NOT NULL,
    UNIQUE(mission_id, request_id)
);
CREATE INDEX blood_multi_permission_modes_by_mission
    ON blood_multi_permission_modes(mission_id, sequence);

CREATE TABLE blood_multi_repair_commands (
    request_id TEXT PRIMARY KEY NOT NULL,
    mission_id TEXT NOT NULL,
    build_id TEXT NOT NULL,
    review_id TEXT NOT NULL,
    request_json TEXT NOT NULL,
    created_ms INTEGER NOT NULL
);

CREATE TABLE blood_worker_permissions (
    sequence INTEGER PRIMARY KEY,
    permission_id TEXT NOT NULL UNIQUE,
    mission_id TEXT NOT NULL,
    build_id TEXT NOT NULL,
    slice_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL,
    generation INTEGER NOT NULL CHECK(generation >= 0),
    project_id TEXT NOT NULL,
    mode TEXT NOT NULL CHECK(mode IN ('ask_for_approval','accept_edits','full_access')),
    tool TEXT NOT NULL,
    path TEXT NOT NULL,
    args_json TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending'
        CHECK(status IN ('pending','allowed','denied','consumed')),
    created_ms INTEGER NOT NULL,
    updated_ms INTEGER NOT NULL
);
CREATE INDEX blood_worker_permissions_by_attempt
    ON blood_worker_permissions(mission_id, attempt_id, sequence);
CREATE TABLE blood_worker_permission_answers (
    mission_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    permission_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL,
    decision TEXT NOT NULL CHECK(decision IN ('allow','deny')),
    created_ms INTEGER NOT NULL,
    PRIMARY KEY(mission_id, request_id)
);

CREATE TABLE blood_lifecycle_resumes (
    mission_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    build_id TEXT NOT NULL,
    completed INTEGER NOT NULL DEFAULT 0 CHECK(completed IN (0,1)),
    created_ms INTEGER NOT NULL,
    completed_ms INTEGER,
    PRIMARY KEY(mission_id, request_id)
);
CREATE TABLE blood_lifecycle_resume_items (
    mission_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    build_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN ('worker','verify')),
    target_id TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    PRIMARY KEY(mission_id, request_id, kind, target_id)
);
CREATE INDEX blood_lifecycle_resumes_by_mission
    ON blood_lifecycle_resumes(mission_id, created_ms);

CREATE TABLE blood_multi_adjustments (
    request_id TEXT PRIMARY KEY NOT NULL,
    mission_id TEXT NOT NULL,
    build_id TEXT NOT NULL,
    request_json TEXT NOT NULL,
    receipt_json TEXT NOT NULL,
    created_ms INTEGER NOT NULL
);
CREATE TABLE blood_multi_slice_retirements (
    build_id TEXT NOT NULL,
    slice_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    previous_state TEXT NOT NULL CHECK(previous_state IN ('queued','failed','interrupted')),
    attempt_id TEXT,
    title TEXT NOT NULL,
    requires_json TEXT NOT NULL,
    reference_ids_json TEXT NOT NULL,
    error_code TEXT,
    retired_ms INTEGER NOT NULL,
    PRIMARY KEY(build_id, slice_id)
);
CREATE INDEX blood_multi_retirements_by_request
    ON blood_multi_slice_retirements(request_id);

CREATE TABLE blood_build_agent_selections (
    build_id TEXT PRIMARY KEY NOT NULL REFERENCES blood_multi_builds(build_id),
    worker_selection TEXT NOT NULL CHECK(json_valid(worker_selection)),
    verify_selection TEXT NOT NULL CHECK(json_valid(verify_selection))
);

CREATE TABLE blood_plan_cancellations (
    request_id TEXT PRIMARY KEY NOT NULL,
    turn_request_id TEXT NOT NULL REFERENCES plan_turns(request_id),
    created_ms INTEGER NOT NULL
);

CREATE TABLE blood_script_runs (
    scope_key TEXT NOT NULL,
    script_id TEXT NOT NULL,
    name TEXT NOT NULL,
    command TEXT NOT NULL,
    run_id TEXT NOT NULL UNIQUE,
    state TEXT NOT NULL CHECK(state IN
        ('running','finished','failed','stopped','interrupted','cleanup_failed')),
    exit_code INTEGER,
    output TEXT NOT NULL DEFAULT ''
        CHECK(length(CAST(output AS BLOB)) <= 24576),
    PRIMARY KEY (scope_key, script_id)
);
CREATE TABLE blood_script_run_leases (
    scope_key TEXT NOT NULL,
    script_id TEXT NOT NULL,
    operation TEXT NOT NULL,
    run_id TEXT,
    PRIMARY KEY (scope_key, script_id)
);

CREATE TABLE blood_skill_registry (
    skill_id TEXT PRIMARY KEY NOT NULL CHECK(length(skill_id) = 36),
    revision INTEGER NOT NULL CHECK(revision >= 1),
    enabled INTEGER NOT NULL DEFAULT 0 CHECK(enabled IN (0, 1))
) STRICT;
CREATE TABLE blood_skill_versions (
    skill_id TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK(revision >= 1),
    name TEXT NOT NULL CHECK(length(name) > 0 AND length(CAST(name AS BLOB)) <= 128),
    description TEXT NOT NULL CHECK(length(CAST(description AS BLOB)) <= 1024),
    markdown TEXT NOT NULL CHECK(length(CAST(markdown AS BLOB)) <= 16777216),
    roles_json TEXT NOT NULL CHECK(json_valid(roles_json)),
    project_ids_json TEXT NOT NULL CHECK(json_valid(project_ids_json)),
    PRIMARY KEY(skill_id, revision),
    FOREIGN KEY(skill_id) REFERENCES blood_skill_registry(skill_id)
) STRICT;
CREATE TABLE blood_skill_operations (
    request_id TEXT PRIMARY KEY NOT NULL CHECK(length(request_id) = 36),
    action TEXT NOT NULL CHECK(action IN ('publish', 'set_enabled')),
    payload TEXT NOT NULL,
    skill_id TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK(revision >= 1),
    enabled INTEGER NOT NULL CHECK(enabled IN (0, 1))
) STRICT;

CREATE TABLE blood_skill_deliveries (
    mission_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL,
    generation_key TEXT NOT NULL,
    generation INTEGER NOT NULL,
    role TEXT NOT NULL CHECK(role IN ('plan','specify','worker','verify')),
    project_ids TEXT NOT NULL CHECK(json_valid(project_ids)),
    allow_script_control INTEGER NOT NULL CHECK(allow_script_control IN (0,1)),
    allow_skills INTEGER NOT NULL CHECK(allow_skills IN (0,1)),
    PRIMARY KEY (mission_id, attempt_id, generation_key)
);
CREATE TABLE blood_skill_delivery_items (
    mission_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL,
    generation_key TEXT NOT NULL,
    position INTEGER NOT NULL,
    skill_id TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK(revision > 0),
    payload TEXT NOT NULL CHECK(json_valid(payload)),
    PRIMARY KEY (mission_id, attempt_id, generation_key, position),
    UNIQUE (mission_id, attempt_id, generation_key, skill_id),
    FOREIGN KEY (mission_id, attempt_id, generation_key)
        REFERENCES blood_skill_deliveries(mission_id, attempt_id, generation_key)
);
CREATE TABLE blood_skill_delivery_receipts (
    mission_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL,
    generation_key TEXT NOT NULL,
    generation INTEGER NOT NULL CHECK(generation >= 0),
    skill_id TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK(revision > 0),
    PRIMARY KEY (mission_id, attempt_id, generation_key, skill_id)
);
CREATE TABLE blood_skill_files (
    skill_id TEXT NOT NULL CHECK(length(skill_id) = 36),
    revision INTEGER NOT NULL CHECK(revision >= 1),
    path TEXT NOT NULL CHECK(length(CAST(path AS BLOB)) BETWEEN 1 AND 512),
    content TEXT NOT NULL CHECK(length(CAST(content AS BLOB)) <= 12582912),
    PRIMARY KEY(skill_id, revision, path),
    FOREIGN KEY(skill_id, revision) REFERENCES blood_skill_versions(skill_id, revision)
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
CREATE TABLE blood_skill_install_requests (
    request_id TEXT PRIMARY KEY NOT NULL CHECK(length(request_id) = 36),
    payload TEXT NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN ('managed','local','project')),
    external_id TEXT NOT NULL,
    skill_id TEXT NOT NULL CHECK(length(skill_id) = 36),
    revision INTEGER NOT NULL CHECK(revision >= 1)
) STRICT;
CREATE TABLE blood_project_workflow_approvals (
    project_id TEXT PRIMARY KEY NOT NULL CHECK(length(project_id) = 36),
    approval_key TEXT NOT NULL CHECK(length(approval_key) BETWEEN 1 AND 512),
    legacy INTEGER NOT NULL DEFAULT 0 CHECK(legacy IN (0, 1))
) STRICT;
CREATE TABLE blood_project_workflow_items (
    project_id TEXT NOT NULL CHECK(length(project_id) = 36),
    role TEXT NOT NULL CHECK(role IN ('plan','specify','worker','verify')),
    position INTEGER NOT NULL CHECK(position >= 0),
    skill_id TEXT NOT NULL CHECK(length(skill_id) = 36),
    revision INTEGER NOT NULL CHECK(revision >= 1),
    name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 128),
    PRIMARY KEY (project_id, role, position),
    UNIQUE (project_id, role, skill_id),
    FOREIGN KEY (project_id) REFERENCES blood_project_workflow_approvals(project_id),
    FOREIGN KEY (skill_id, revision) REFERENCES blood_skill_versions(skill_id, revision)
) STRICT;
CREATE TABLE blood_lifecycle_handoffs (
    mission_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    build_id TEXT NOT NULL,
    operation_id TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    PRIMARY KEY(mission_id, request_id)
);
CREATE TABLE blood_integration_retries (
    mission_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    build_id TEXT NOT NULL,
    slice_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    layout TEXT NOT NULL CHECK(layout IN ('multi','single')),
    expected_tip TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    PRIMARY KEY(mission_id, request_id)
);

CREATE TABLE blood_codemode_approval_leases (
    lease_id TEXT PRIMARY KEY,
    scope TEXT NOT NULL CHECK(scope IN ('plan','onboarding','specify','worker','verify','subagent')),
    conversation_id TEXT NOT NULL,
    turn_id TEXT NOT NULL,
    script_id TEXT NOT NULL,
    mission_id TEXT NOT NULL,
    mode TEXT NOT NULL CHECK(mode IN ('ask_for_approval','accept_edits','full_access')),
    can_switch_mode INTEGER NOT NULL CHECK(can_switch_mode IN (0,1)),
    session_id TEXT,
    session_target TEXT,
    active INTEGER NOT NULL DEFAULT 1 CHECK(active IN (0,1)),
    created_ms INTEGER NOT NULL CHECK(created_ms >= 0),
    closed_ms INTEGER CHECK(closed_ms IS NULL OR closed_ms >= created_ms)
);
CREATE INDEX blood_codemode_approval_leases_by_turn
    ON blood_codemode_approval_leases(scope, conversation_id, turn_id, active);
CREATE TABLE blood_codemode_approval_tickets (
    approval_id TEXT PRIMARY KEY,
    lease_id TEXT NOT NULL,
    scope TEXT NOT NULL CHECK(scope IN ('plan','onboarding','specify','worker','verify','subagent')),
    conversation_id TEXT NOT NULL,
    turn_id TEXT NOT NULL,
    script_id TEXT NOT NULL,
    tool_name TEXT NOT NULL,
    action_json TEXT NOT NULL,
    issued_mode TEXT NOT NULL CHECK(issued_mode IN ('ask_for_approval','accept_edits','full_access')),
    can_approve_for_session INTEGER NOT NULL CHECK(can_approve_for_session IN (0,1)),
    ordinal INTEGER NOT NULL CHECK(ordinal BETWEEN 1 AND 1000000),
    decision_claimed INTEGER NOT NULL DEFAULT 0 CHECK(decision_claimed IN (0,1)),
    resolved_status TEXT,
    created_ms INTEGER NOT NULL CHECK(created_ms >= 0)
);
CREATE INDEX blood_codemode_approval_tickets_by_lease
    ON blood_codemode_approval_tickets(lease_id, decision_claimed);

ALTER TABLE blood_delivery_results ADD COLUMN verdict_receipt TEXT;
