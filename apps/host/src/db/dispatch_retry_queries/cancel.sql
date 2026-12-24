-- Stop and supersession settle the whole logical operation, whatever attempt it
-- reached, so a Stop racing a claim always wins.
UPDATE dispatch_retries
SET state = 'settled',
    outcome = 'cancelled',
    claim_owner = NULL,
    claim_expires_ms = NULL,
    updated_ms = :now_ms
WHERE scope = :scope
  AND logical_id = :logical_id
  AND state IN ('scheduled','claimed','parked')
