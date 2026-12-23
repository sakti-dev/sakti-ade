SELECT b.mission_id,g.operation_id,b.build_id FROM slice_generations g JOIN build_authorizations b USING(build_id)
JOIN mission_approvals a USING(mission_id) JOIN mission_delivery_gate d USING(mission_id,build_id)
LEFT JOIN lifecycle_state s USING(build_id) WHERE g.state='planning' AND b.state='ready'
AND d.spec_revision=b.revision AND d.approved_revision=b.revision
AND coalesce(s.phase,'build')='build' AND coalesce(s.resume_required,0)=0 AND s.review_id IS NULL AND s.blocker IS NULL
AND NOT EXISTS(SELECT 1 FROM specify_turns t WHERE t.turn_id=g.operation_id OR (t.mission_id=b.mission_id AND t.state IN ('queued','running')))
ORDER BY a.sequence LIMIT 1
