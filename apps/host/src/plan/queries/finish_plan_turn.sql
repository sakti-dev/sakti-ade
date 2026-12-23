UPDATE plan_turns
SET status = :status, error_code = :error_code, error_project_id = :error_project_id
WHERE request_id = :request_id AND status = 'running'
