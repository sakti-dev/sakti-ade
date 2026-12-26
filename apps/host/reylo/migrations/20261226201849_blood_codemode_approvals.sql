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
create index blood_codemode_approval_leases_by_turn
    ON blood_codemode_approval_leases(scope, conversation_id, turn_id, active);
create index blood_codemode_approval_tickets_by_lease
    ON blood_codemode_approval_tickets(lease_id, decision_claimed);
