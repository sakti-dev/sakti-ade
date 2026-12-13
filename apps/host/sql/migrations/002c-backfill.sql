INSERT INTO explorations(exploration_id, request_id, status, findings_text, error_code, error_project_id)
SELECT ?1, request_id, status, assistant_text, error_code, error_project_id
FROM plan_turns WHERE request_id=?2;
