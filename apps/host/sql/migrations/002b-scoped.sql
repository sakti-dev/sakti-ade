SELECT request_id FROM plan_turns t
WHERE EXISTS(SELECT 1 FROM plan_turn_projects p WHERE p.request_id=t.request_id)
ORDER BY sequence;
