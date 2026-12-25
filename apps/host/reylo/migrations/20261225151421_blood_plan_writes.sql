drop trigger inherit_worker_permission_mode;
CREATE TABLE plan_turn_projects (
    request_id TEXT NOT NULL REFERENCES plan_turns(request_id),
    ordinal INTEGER NOT NULL,
    project_id TEXT NOT NULL REFERENCES projects(project_id),
    name TEXT NOT NULL,
    commit_id TEXT,
    PRIMARY KEY (request_id, ordinal)
) STRICT;
CREATE TABLE plan_turn_selections (
    request_id TEXT PRIMARY KEY NOT NULL REFERENCES plan_turns(request_id),
    requested_selection_json TEXT
        CHECK (requested_selection_json IS NULL OR json_valid(requested_selection_json)),
    effective_selection_json TEXT NOT NULL CHECK (json_valid(effective_selection_json))
) STRICT;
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
