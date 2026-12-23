UPDATE explorations
SET status = :status, error_code = :error_code, error_project_id = :error_project_id
WHERE exploration_id = :exploration_id AND status = 'running'
