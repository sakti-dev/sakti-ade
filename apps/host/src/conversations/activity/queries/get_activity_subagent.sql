SELECT id, preset, title, task, reply, status, started_ms, ended_ms
FROM subagent_runs
WHERE parent_scope = :parent_scope AND parent_id = :parent_id AND parent_ordinal = :parent_ordinal
