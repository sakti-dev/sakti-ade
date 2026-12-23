SELECT t.request_id, t.status, t.user_text, t.assistant_text, t.error_code, t.error_project_id,
       e.exploration_id,
       CASE WHEN s.explicit = 1 THEN s.selection_json END AS selection_json,
       COALESCE(a.attempt_id, t.request_id) AS operation_id,
       EXISTS(SELECT 1 FROM plan_index_failures f WHERE f.request_id = t.request_id) AS index_unavailable
FROM plan_turns t
LEFT JOIN explorations e USING(request_id)
LEFT JOIN plan_answer_selections s USING(request_id)
LEFT JOIN captain_attempts a ON a.logical_id = t.request_id
WHERE t.request_id = :request_id
