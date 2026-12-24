SELECT retry_id, scope, conversation, logical_id, attempt_id, attempt_number,
       not_before_ms, state, outcome, claim_owner, claim_expires_ms, failure_code, updated_ms
FROM dispatch_retries
WHERE scope = :scope AND logical_id = :logical_id
