INSERT INTO conversation_tool_calls (
    scope, turn_id, ordinal, name, started_ms, kind, path,
    parent_script_id, project, target_summary, detail_preview, parallel_group
)
SELECT :scope, :turn_id, next, :name, :started_ms, :kind, :path::nullable(text),
    :parent_script_id::nullable(text), :project::nullable(text), :target_summary::nullable(text),
    :detail_preview::nullable(text), :parallel_group::nullable(text)
FROM (
    SELECT coalesce(max(ordinal), 0) + 1 AS next
    FROM conversation_tool_calls WHERE scope = :scope AND turn_id = :turn_id
)
WHERE next <= :limit::integer
RETURNING ordinal
