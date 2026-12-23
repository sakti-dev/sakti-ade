INSERT INTO codemode_bash_output(
    id, scope, conversation_id, turn_id, script_id, ordinal, project_id, root_path, cwd_path,
    root_identity, cwd_identity, file_identity, command, state, started_ms
)
VALUES (:id, :scope, :conversation_id, :turn_id, :script_id, :ordinal, :project_id,
        :root_path, :cwd_path, :root_identity, :cwd_identity, x'', :command, 'writing', :started_ms)
ON CONFLICT(id) DO NOTHING
