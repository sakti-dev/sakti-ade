-- The last physical attempt failed safely: no successor exists, so the wait is
-- finished by the caller that observed that attempt and by nothing else.
UPDATE dispatch_retries
SET state = 'settled',
    outcome = 'exhausted',
    claim_owner = NULL,
    claim_expires_ms = NULL,
    updated_ms = :now_ms
WHERE scope = :scope
  AND logical_id = :logical_id
  AND attempt_id = :attempt_id
  AND state IN ('scheduled','claimed')
