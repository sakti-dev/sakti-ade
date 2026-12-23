SELECT t.turn_id,t.mission_id,a.selection_json,t.message,w.slice_id
FROM toolkit_leader_turns t JOIN lifecycle_state s USING(build_id,round)
JOIN build_authorizations b USING(build_id,mission_id)
JOIN mission_delivery_gate g USING(mission_id,build_id)
JOIN mission_approvals a USING(mission_id)
JOIN lifecycle_worker_attempts w USING(build_id,attempt_id)
JOIN worker_runs r ON r.operation_id=t.source_operation AND r.attempt_id=t.attempt_id
WHERE t.state='queued' AND s.phase='build' AND s.resume_required=0 AND s.review_id IS NULL
  AND b.state='ready' AND g.spec_revision=b.revision AND g.approved_revision=b.revision
ORDER BY t.seq LIMIT 1
