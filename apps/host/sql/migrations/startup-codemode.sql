CREATE TABLE IF NOT EXISTS codemode_runs (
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
CREATE INDEX IF NOT EXISTS codemode_runs_by_scope
    ON codemode_runs(scope, turn_id, ordinal);

CREATE TABLE IF NOT EXISTS codemode_store (
    scope TEXT NOT NULL CHECK(scope IN ('plan','onboarding','specify','worker','verify','subagent')),
    conversation_id TEXT NOT NULL,
    key TEXT NOT NULL CHECK(length(key) >= 1),
    value_json TEXT NOT NULL,
    updated_ms INTEGER NOT NULL CHECK(updated_ms >= 0),
    PRIMARY KEY(scope, conversation_id, key)
) STRICT;

CREATE TABLE IF NOT EXISTS codemode_overflow_artifacts (
    artifact_id TEXT PRIMARY KEY,
    scope TEXT NOT NULL CHECK(scope IN ('plan','onboarding','specify','worker','verify','subagent')),
    conversation_id TEXT NOT NULL,
    turn_id TEXT NOT NULL,
    script_id TEXT,
    relative_path TEXT NOT NULL,
    total_bytes INTEGER NOT NULL CHECK(total_bytes >= 0),
    created_ms INTEGER NOT NULL CHECK(created_ms >= 0)
) STRICT;

CREATE TABLE IF NOT EXISTS codemode_pending_approvals (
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
CREATE INDEX IF NOT EXISTS codemode_pending_approvals_by_scope
    ON codemode_pending_approvals(scope, turn_id, status);

CREATE TABLE IF NOT EXISTS project_onboarding_notifications (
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
CREATE INDEX IF NOT EXISTS project_onboarding_notifications_by_delivered_ms
    ON project_onboarding_notifications(delivered_ms, created_ms);
