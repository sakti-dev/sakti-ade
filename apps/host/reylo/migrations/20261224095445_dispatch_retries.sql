CREATE TABLE dispatch_retries (
    seq INTEGER PRIMARY KEY,
    retry_id TEXT NOT NULL UNIQUE,
    scope TEXT NOT NULL CHECK(scope IN ('plan','onboarding','specify','worker','verify','subagent')),
    conversation TEXT NOT NULL,
    logical_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL,
    attempt_number INTEGER NOT NULL CHECK(attempt_number BETWEEN 2 AND 4),
    not_before_ms INTEGER NOT NULL CHECK(not_before_ms >= 0),
    state TEXT NOT NULL CHECK(state IN ('scheduled','claimed','parked','settled')),
    outcome TEXT CHECK(outcome IN ('succeeded','abandoned','cancelled','exhausted')),
    claim_owner TEXT,
    claim_expires_ms INTEGER,
    failure_code TEXT NOT NULL CHECK(length(CAST(failure_code AS BLOB)) BETWEEN 1 AND 64),
    updated_ms INTEGER NOT NULL CHECK(updated_ms >= 0),
    CHECK((state = 'claimed') = (claim_owner IS NOT NULL AND claim_expires_ms IS NOT NULL)),
    CHECK((state = 'settled') = (outcome IS NOT NULL)),
    UNIQUE(scope, logical_id)
) STRICT;
create index dispatch_retries_by_conversation
    ON dispatch_retries(scope, conversation, seq);
create index dispatch_retries_by_due
    ON dispatch_retries(state, not_before_ms, seq);
