SELECT b.build_id, b.revision, COALESCE(s.phase, 'build') AS phase,
       COALESCE(s.round, 1) AS round, COALESCE(s.version, 1) AS version,
       s.review_id, s.blocker, COALESCE(s.resume_required, 0) AS resume_required
FROM mission_approvals a
LEFT JOIN mission_delivery_gate g USING(mission_id)
LEFT JOIN build_authorizations b USING(mission_id, build_id)
LEFT JOIN lifecycle_state s ON s.build_id = b.build_id
WHERE a.mission_id = :mission_id
