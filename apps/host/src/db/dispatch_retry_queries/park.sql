-- Startup recovery: an unfinished wait keeps its row and its budget but grants no
-- dispatch authority until the explicit Resume All re-admits it.
UPDATE dispatch_retries
SET state = 'parked',
    claim_owner = NULL,
    claim_expires_ms = NULL,
    updated_ms = :now_ms
WHERE state IN ('scheduled','claimed')
