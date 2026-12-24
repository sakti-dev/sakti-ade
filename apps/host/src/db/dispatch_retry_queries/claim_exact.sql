-- The local waiter that scheduled this exact successor claims it, never another
-- operation's work, and never ahead of an earlier live wait in its own
-- conversation. A parked wait is not live and blocks nothing.
UPDATE dispatch_retries
SET state = 'claimed',
    claim_owner = :owner,
    claim_expires_ms = CAST(:now_ms AS INTEGER) + CAST(:lease_ms AS INTEGER),
    updated_ms = :now_ms
WHERE retry_id = :retry_id
  AND attempt_id = :attempt_id
  AND state = 'scheduled'
  AND not_before_ms <= :now_ms
  AND NOT EXISTS (
      SELECT 1
      FROM dispatch_retries earlier
      WHERE earlier.scope = dispatch_retries.scope
        AND earlier.conversation = dispatch_retries.conversation
        AND earlier.seq < dispatch_retries.seq
        AND earlier.state IN ('scheduled','claimed')
  )
RETURNING retry_id, scope, conversation, logical_id, attempt_id, attempt_number,
          failure_code, claim_expires_ms
