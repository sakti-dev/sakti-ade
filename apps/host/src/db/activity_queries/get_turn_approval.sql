SELECT approval_id, scope, conversation_id, turn_id, script_id, tool_name, title, summary,
       project, command, cwd, path, diff_preview, paused_line, current_mode, can_switch_mode, status, created_ms
FROM codemode_pending_approvals
WHERE scope = :scope AND turn_id = :turn_id AND status = 'pending'
ORDER BY created_ms, approval_id
LIMIT 1
