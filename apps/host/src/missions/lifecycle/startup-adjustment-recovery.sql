UPDATE lifecycle_state SET resume_required=1,version=version+1
WHERE phase='build' AND resume_required=0 AND EXISTS(
    SELECT 1 FROM leader_adjustments j WHERE j.build_id=lifecycle_state.build_id
      AND j.state='holding' AND j.expected_version=lifecycle_state.version);
