-- The explicit resume for exactly this logical operation at exactly this
-- attempt, only after the role proved its own authorization. No pattern of
-- un-parking every row exists here.
UPDATE dispatch_retries
SET state = 'scheduled',
    updated_ms = :now_ms
WHERE scope = :scope
  AND logical_id = :logical_id
  AND attempt_id = :attempt_id
  AND state = 'parked'
