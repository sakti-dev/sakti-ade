SELECT relative_path, total_bytes
FROM codemode_overflow_artifacts
WHERE artifact_id = :artifact_id
