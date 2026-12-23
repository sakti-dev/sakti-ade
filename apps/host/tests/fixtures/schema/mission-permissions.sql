CREATE TABLE IF NOT EXISTS mission_permission_modes (
    mission_id TEXT PRIMARY KEY REFERENCES mission_approvals(mission_id),
    mode TEXT NOT NULL CHECK(mode IN ('ask_for_approval','accept_edits','full_access'))
);

CREATE TRIGGER IF NOT EXISTS inherit_worker_permission_mode
AFTER INSERT ON lifecycle_state
BEGIN
    INSERT INTO worker_modes(build_id, mode)
    SELECT NEW.build_id, p.mode
    FROM build_authorizations AS b
    JOIN mission_permission_modes AS p USING(mission_id)
    WHERE b.build_id = NEW.build_id
    ON CONFLICT(build_id) DO NOTHING;
END;
