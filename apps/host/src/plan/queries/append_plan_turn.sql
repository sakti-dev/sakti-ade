UPDATE plan_turns
SET assistant_text = assistant_text || :chunk
WHERE request_id = :request_id AND status = 'running'
