UPDATE explorations
SET findings_text = findings_text || :chunk
WHERE exploration_id = :exploration_id AND status = 'running'
