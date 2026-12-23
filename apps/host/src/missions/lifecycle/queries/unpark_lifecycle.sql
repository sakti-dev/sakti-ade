UPDATE lifecycle_state SET resume_required = 0, version = version + 1
WHERE build_id = :build_id AND version = :version AND phase IN ('build', 'verify')
  AND round = :round AND resume_required = 1
