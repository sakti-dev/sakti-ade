UPDATE leader_adjustments AS j SET expected_version = :resumed_version
WHERE j.build_id = :build_id AND j.state = 'holding' AND j.expected_version = :previous_version
  AND EXISTS(
      SELECT 1 FROM leader_adjustment_messages h
      JOIN lifecycle_state s USING(build_id)
      JOIN build_authorizations b USING(build_id, mission_id)
      JOIN mission_delivery_gate g USING(build_id, mission_id)
      WHERE h.turn_id = j.turn_id AND h.build_id = j.build_id
        AND s.version = :resumed_version AND s.resume_required = 0 AND s.blocker IS NULL
        AND s.phase = h.phase AND s.round = h.round AND s.review_id IS h.review_id
        AND b.state = 'ready' AND b.revision = h.revision
        AND g.spec_revision = h.revision AND g.approved_revision = h.revision
  )
