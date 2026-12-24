-- Claim the earliest due wait whose conversation has nothing earlier live.
-- A parked wait is paused behind its own exact resume, not live work, so it
-- cannot deadlock a newly admitted turn. Other conversations always proceed.
UPDATE dispatch_retries
SET state = 'claimed',
    claim_owner = :owner,
    claim_expires_ms = CAST(:now_ms AS INTEGER) + CAST(:lease_ms AS INTEGER),
    updated_ms = :now_ms
WHERE seq = (
    SELECT candidate.seq
    FROM dispatch_retries candidate
    WHERE candidate.state = 'scheduled'
      AND candidate.not_before_ms <= :now_ms
      AND NOT EXISTS (
          SELECT 1
          FROM dispatch_retries earlier
          WHERE earlier.scope = candidate.scope
            AND earlier.conversation = candidate.conversation
            AND earlier.seq < candidate.seq
            AND earlier.state IN ('scheduled','claimed')
      )
    ORDER BY candidate.seq
    LIMIT 1
)
RETURNING retry_id, scope, conversation, logical_id, attempt_id, attempt_number,
          failure_code, claim_expires_ms
