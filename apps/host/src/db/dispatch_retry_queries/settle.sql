-- Settlement is conditioned on the claim owner and its authoritative attempt, so
-- a stale callback, a cancelled wait or a later attempt cannot be settled.
UPDATE dispatch_retries
SET state = 'settled',
    outcome = :outcome,
    claim_owner = NULL,
    claim_expires_ms = NULL,
    updated_ms = :now_ms
WHERE retry_id = :retry_id
  AND attempt_id = :attempt_id
  AND claim_owner = :claim_owner
  AND state = 'claimed'
