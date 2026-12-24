-- One row per logical operation, advanced in place. The WHERE clause keeps a
-- stale callback, a settled operation or a parked wait from minting a successor.
INSERT INTO dispatch_retries (
    retry_id, scope, conversation, logical_id, attempt_id, attempt_number,
    not_before_ms, state, failure_code, updated_ms
) VALUES (
    :retry_id, :scope, :conversation, :logical_id, CAST(:successor AS TEXT), 2,
    CAST(:failed_ms AS INTEGER) + CAST(:step_ms AS INTEGER), 'scheduled', :failure_code, :failed_ms
)
ON CONFLICT(scope, logical_id) DO UPDATE SET
    conversation = excluded.conversation,
    attempt_id = excluded.attempt_id,
    attempt_number = dispatch_retries.attempt_number + 1,
    not_before_ms = excluded.updated_ms
        + dispatch_retries.attempt_number * CAST(:step_ms AS INTEGER),
    state = 'scheduled',
    outcome = NULL,
    claim_owner = NULL,
    claim_expires_ms = NULL,
    failure_code = excluded.failure_code,
    updated_ms = excluded.updated_ms
WHERE dispatch_retries.attempt_id = CAST(:attempt_id AS TEXT)
  AND dispatch_retries.state IN ('scheduled','claimed')
  AND dispatch_retries.attempt_number < CAST(:max_attempts AS INTEGER)
RETURNING retry_id, attempt_number, not_before_ms
