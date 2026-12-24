ALTER TABLE captain_identity ADD COLUMN permission_mode TEXT NOT NULL DEFAULT 'accept_edits'
    CHECK(permission_mode IN ('ask_for_approval','accept_edits','full_access'));

CREATE TABLE mission_permission_overrides (
    mission_id TEXT PRIMARY KEY REFERENCES mission_approvals(mission_id),
    mode TEXT NOT NULL CHECK(mode IN ('ask_for_approval','accept_edits','full_access'))
);
