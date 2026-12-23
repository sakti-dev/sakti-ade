UPDATE plan_turns
SET status = 'interrupted', error_code = 'host_interrupted'
WHERE status = 'running'
