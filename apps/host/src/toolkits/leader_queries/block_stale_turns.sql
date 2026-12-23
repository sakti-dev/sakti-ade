UPDATE toolkit_leader_turns SET state='blocked',error_code='stale_build'
WHERE state='queued' AND NOT EXISTS(SELECT 1 FROM lifecycle_state s
  WHERE s.build_id=toolkit_leader_turns.build_id AND s.phase='build'
    AND s.round=toolkit_leader_turns.round AND s.review_id IS NULL)
