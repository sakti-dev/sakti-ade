SELECT ordinal, name, failed, started_ms, ended_ms, kind, path, parent_script_id,
       project, target_summary, detail_preview, duration_ms, parallel_group, pending_approval
FROM conversation_tool_calls
WHERE scope = :scope AND turn_id = :turn_id
ORDER BY ordinal
LIMIT :limit
