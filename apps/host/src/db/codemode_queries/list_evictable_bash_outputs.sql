SELECT id, file_identity FROM codemode_bash_output
WHERE state != 'writing' ORDER BY ended_ms, id
