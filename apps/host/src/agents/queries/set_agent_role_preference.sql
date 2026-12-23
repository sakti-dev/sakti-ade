INSERT INTO agent_role_preferences (role, selection_json)
VALUES (:role, :selection_json)
ON CONFLICT(role) DO UPDATE SET selection_json = excluded.selection_json
