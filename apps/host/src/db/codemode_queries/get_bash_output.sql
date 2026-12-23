SELECT conversation_id, turn_id, script_id, ordinal, project_id, root_path, cwd_path,
       root_identity, cwd_identity, command, state, exit_code, truncated, file_identity, total_bytes
FROM codemode_bash_output
WHERE scope = :scope AND conversation_id = :conversation_id AND id = :id AND state != 'writing'
