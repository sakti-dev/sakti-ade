//! Durable waiting for a pre-dispatch retry, keyed by the logical operation.
//!
//! A role journal owns its turn, its dispatch evidence and its authority. This
//! journal only records that the same logical operation may offer the prompt
//! again after a bounded backoff, which fresh physical attempt is allowed to do
//! it, and whether an earlier claim still owns that wait. Reading a row never
//! grants authority: only a claim that has not expired does, and only after the
//! role re-proves its own boundary.
use reylo::sqlx::{self, SqliteConnection};
use uuid::Uuid;

#[rustfmt::skip]
#[allow(dead_code, reason = "Reylo generates additional query methods")]
#[allow(clippy::clone_on_copy, reason = "Reylo 0.13 clones borrowed query parameters")]
#[path = "dispatch_retry_queries.rs"]
mod queries;

/// The original physical attempt plus the three the policy allows after it.
pub(crate) const MAX_ATTEMPTS: u32 = 4;
/// Each successor waits one more step than the attempt it replaces did.
pub(crate) const STEP_MS: u64 = 3_000;

/// The wait before physical attempt `attempt_number`, whose original is 1.
pub(crate) fn backoff_ms(attempt_number: u32) -> Option<u64> {
    (2..=MAX_ATTEMPTS)
        .contains(&attempt_number)
        .then(|| u64::from(attempt_number - 1) * STEP_MS)
}

/// How a wait ends. `Exhausted` is written by the store; the rest by a claimer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Succeeded,
    Abandoned,
    Cancelled,
    Exhausted,
}

impl Outcome {
    fn key(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Abandoned => "abandoned",
            Self::Cancelled => "cancelled",
            Self::Exhausted => "exhausted",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        match key {
            "succeeded" => Some(Self::Succeeded),
            "abandoned" => Some(Self::Abandoned),
            "cancelled" => Some(Self::Cancelled),
            "exhausted" => Some(Self::Exhausted),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    Scheduled,
    Claimed,
    Parked,
    Settled,
}

impl State {
    fn from_key(key: &str) -> Option<Self> {
        match key {
            "scheduled" => Some(Self::Scheduled),
            "claimed" => Some(Self::Claimed),
            "parked" => Some(Self::Parked),
            "settled" => Some(Self::Settled),
            _ => None,
        }
    }
}

/// A safe failure: the role journal already recorded `attempt_id` with dispatch
/// evidence `not_dispatched`, and `successor` is the fresh attempt to launch.
pub(crate) struct Failure<'a> {
    pub(crate) scope: &'a str,
    /// Orders waits within a scope, so a later turn cannot overtake a backoff.
    pub(crate) conversation: &'a str,
    pub(crate) logical_id: &'a str,
    pub(crate) attempt_id: &'a str,
    pub(crate) successor: &'a str,
    /// The sanitized failure that justifies the wait, never a payload.
    pub(crate) code: &'a str,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Admission {
    Scheduled {
        retry_id: String,
        attempt_number: u32,
        not_before_ms: u64,
    },
    /// The budget is spent; the wait is settled and the caller fails the turn.
    Exhausted,
    /// A stale callback, a settled operation or a parked wait: zero successors.
    Stale,
}

/// One owned wait. Only `claim_owner` may settle `attempt_id`, and only until
/// the role's own checks stop agreeing; the lease ends its dispatch authority.
#[derive(Clone, Debug)]
pub(crate) struct Claim {
    pub(crate) retry_id: String,
    pub(crate) scope: String,
    pub(crate) conversation: String,
    pub(crate) logical_id: String,
    pub(crate) attempt_id: String,
    pub(crate) attempt_number: u32,
    pub(crate) failure_code: String,
    pub(crate) claim_owner: String,
    pub(crate) claim_expires_ms: u64,
}

impl Claim {
    /// An expired lease grants no dispatch authority, so never offer its prompt.
    pub(crate) fn expired(&self, now_ms: u64) -> bool {
        now_ms >= self.claim_expires_ms
    }
}

#[derive(Debug)]
pub(crate) struct Journal {
    pub(crate) attempt_id: String,
    pub(crate) attempt_number: u32,
    pub(crate) not_before_ms: u64,
    pub(crate) state: State,
    pub(crate) outcome: Option<Outcome>,
    pub(crate) claim_owner: Option<String>,
    pub(crate) claim_expires_ms: Option<u64>,
    pub(crate) failure_code: String,
    pub(crate) updated_ms: u64,
}

fn integer(value: u64) -> sqlx::Result<i64> {
    i64::try_from(value).map_err(|error| sqlx::Error::Encode(Box::new(error)))
}

fn count(value: i64) -> sqlx::Result<u32> {
    u32::try_from(value).map_err(|error| sqlx::Error::Decode(Box::new(error)))
}

fn millis(value: i64) -> sqlx::Result<u64> {
    u64::try_from(value).map_err(|error| sqlx::Error::Decode(Box::new(error)))
}

fn invalid(what: &str) -> sqlx::Error {
    sqlx::Error::Protocol(format!("Invalid dispatch retry {what}"))
}

/// A safe failure waits for a fresh physical attempt of the same operation.
///
/// `Stale` means this callback no longer owns the wait, so it mints nothing.
pub(crate) async fn reschedule(
    db: &mut SqliteConnection,
    failure: &Failure<'_>,
    failed_ms: u64,
) -> sqlx::Result<Admission> {
    let retry_id = Uuid::new_v4().to_string();
    let row = queries::reschedule::Query {
        retry_id: &retry_id,
        scope: failure.scope,
        conversation: failure.conversation,
        logical_id: failure.logical_id,
        successor: failure.successor,
        failed_ms: integer(failed_ms)?,
        step_ms: integer(STEP_MS)?,
        max_attempts: integer(u64::from(MAX_ATTEMPTS))?,
        failure_code: failure.code,
        attempt_id: failure.attempt_id,
    }
    .run(&mut *db)
    .await?;
    let Some(row) = row else {
        // No successor was written. Only the caller that observed the last
        // attempt of a live operation may finish it; everything else is stale.
        let live = read(&mut *db, failure.scope, failure.logical_id)
            .await?
            .is_some_and(|journal| {
                journal.state != State::Settled
                    && journal.attempt_id == failure.attempt_id
                    && journal.attempt_number >= MAX_ATTEMPTS
            });
        if !live {
            return Ok(Admission::Stale);
        }
        queries::exhaust::Query {
            scope: failure.scope,
            logical_id: failure.logical_id,
            attempt_id: failure.attempt_id,
            now_ms: integer(failed_ms)?,
        }
        .run(&mut *db)
        .await?;
        return Ok(Admission::Exhausted);
    };
    Ok(Admission::Scheduled {
        retry_id: row.retry_id,
        attempt_number: count(row.attempt_number)?,
        not_before_ms: millis(row.not_before_ms)?,
    })
}

fn next(row: queries::claim::Row, owner: &str) -> sqlx::Result<Claim> {
    Ok(Claim {
        retry_id: row.retry_id,
        scope: row.scope,
        conversation: row.conversation,
        logical_id: row.logical_id,
        attempt_id: row.attempt_id,
        attempt_number: count(row.attempt_number)?,
        failure_code: row.failure_code,
        claim_owner: owner.to_owned(),
        claim_expires_ms: millis(row.claim_expires_ms)?,
    })
}

fn exact(row: queries::claim_exact::Row, owner: &str) -> sqlx::Result<Claim> {
    Ok(Claim {
        retry_id: row.retry_id,
        scope: row.scope,
        conversation: row.conversation,
        logical_id: row.logical_id,
        attempt_id: row.attempt_id,
        attempt_number: count(row.attempt_number)?,
        failure_code: row.failure_code,
        claim_owner: owner.to_owned(),
        claim_expires_ms: millis(row.claim_expires_ms)?,
    })
}

/// The earliest due wait whose conversation has nothing earlier pending. A
/// dispatcher may use it; a local waiter claims its own row instead.
pub(crate) async fn claim_next(
    db: &mut SqliteConnection,
    owner: &str,
    now_ms: u64,
    lease_ms: u64,
) -> sqlx::Result<Option<Claim>> {
    let Some(row) = queries::claim::Query {
        owner: Some(owner),
        now_ms: integer(now_ms)?,
        lease_ms: integer(lease_ms)?,
    }
    .run(&mut *db)
    .await?
    else {
        return Ok(None);
    };
    next(row, owner).map(Some)
}

/// Claim exactly the successor this caller scheduled, never another operation's
/// work and never ahead of an earlier wait in its own conversation.
pub(crate) async fn claim_exact(
    db: &mut SqliteConnection,
    retry_id: &str,
    attempt_id: &str,
    owner: &str,
    now_ms: u64,
    lease_ms: u64,
) -> sqlx::Result<Option<Claim>> {
    let Some(row) = queries::claim_exact::Query {
        owner: Some(owner),
        now_ms: integer(now_ms)?,
        lease_ms: integer(lease_ms)?,
        retry_id,
        attempt_id,
    }
    .run(&mut *db)
    .await?
    else {
        return Ok(None);
    };
    exact(row, owner).map(Some)
}

/// `false` means a stale owner, a stale attempt or a wait that already ended,
/// so the caller's outcome must not be published.
pub(crate) async fn settle(
    db: &mut SqliteConnection,
    claim: &Claim,
    outcome: Outcome,
    now_ms: u64,
) -> sqlx::Result<bool> {
    let changed = queries::settle::Query {
        outcome: Some(outcome.key()),
        now_ms: integer(now_ms)?,
        retry_id: &claim.retry_id,
        attempt_id: &claim.attempt_id,
        claim_owner: &claim.claim_owner,
    }
    .run(&mut *db)
    .await?;
    Ok(changed == 1)
}

/// Stop and supersession end the whole logical operation whatever attempt it
/// reached, so a Stop racing a claim always wins and later settlement fails.
pub(crate) async fn cancel(
    db: &mut SqliteConnection,
    scope: &str,
    logical_id: &str,
    now_ms: u64,
) -> sqlx::Result<bool> {
    let changed = queries::cancel::Query {
        scope,
        logical_id,
        now_ms: integer(now_ms)?,
    }
    .run(&mut *db)
    .await?;
    Ok(changed == 1)
}

/// Startup recovery: every unfinished wait keeps its row and its budget but
/// grants no dispatch authority until its own exact resume re-admits it.
pub(crate) async fn park(db: &mut SqliteConnection, now_ms: u64) -> sqlx::Result<u64> {
    queries::park::Query {
        now_ms: integer(now_ms)?,
    }
    .run(&mut *db)
    .await
}

/// Re-admit exactly one parked wait, after its role proved its own authorization
/// again. Nothing else makes a parked row dispatchable.
pub(crate) async fn resume(
    db: &mut SqliteConnection,
    scope: &str,
    logical_id: &str,
    attempt_id: &str,
    now_ms: u64,
) -> sqlx::Result<bool> {
    let changed = queries::resume::Query {
        scope,
        logical_id,
        attempt_id,
        now_ms: integer(now_ms)?,
    }
    .run(&mut *db)
    .await?;
    Ok(changed == 1)
}

pub(crate) async fn read(
    db: &mut SqliteConnection,
    scope: &str,
    logical_id: &str,
) -> sqlx::Result<Option<Journal>> {
    let Some(row) = queries::read::Query { scope, logical_id }
        .run(&mut *db)
        .await?
    else {
        return Ok(None);
    };
    Ok(Some(Journal {
        attempt_id: row.attempt_id,
        attempt_number: count(row.attempt_number)?,
        not_before_ms: millis(row.not_before_ms)?,
        state: State::from_key(&row.state).ok_or_else(|| invalid("state"))?,
        outcome: row
            .outcome
            .as_deref()
            .map(|key| Outcome::from_key(key).ok_or_else(|| invalid("outcome")))
            .transpose()?,
        claim_owner: row.claim_owner,
        claim_expires_ms: row.claim_expires_ms.map(millis).transpose()?,
        failure_code: row.failure_code,
        updated_ms: millis(row.updated_ms)?,
    }))
}

#[cfg(test)]
mod tests {
    use super::super::activity::Scope;
    use super::*;

    const OWNER: &str = "owner-1";
    const LEASE_MS: u64 = 30_000;

    async fn database() -> (tempfile::TempDir, SqliteConnection) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("host.sqlite3");
        let db = super::super::connect_sqlite(&file, super::super::Policy::ServiceStartup)
            .await
            .unwrap();
        super::super::migrate::prepare(&file).await.unwrap();
        (dir, db)
    }

    fn failure<'a>(
        conversation: &'a str,
        logical_id: &'a str,
        attempt_id: &'a str,
        successor: &'a str,
    ) -> Failure<'a> {
        Failure {
            scope: Scope::Worker.key(),
            conversation,
            logical_id,
            attempt_id,
            successor,
            code: "process_spawn_failed",
        }
    }

    fn scheduled(admission: Admission) -> (String, u32, u64) {
        match admission {
            Admission::Scheduled {
                retry_id,
                attempt_number,
                not_before_ms,
            } => (retry_id, attempt_number, not_before_ms),
            other => panic!("expected a scheduled wait, got {other:?}"),
        }
    }

    #[test]
    fn backoff_waits_three_six_and_nine_seconds_after_the_original() {
        assert_eq!(backoff_ms(1), None);
        assert_eq!(backoff_ms(2), Some(3_000));
        assert_eq!(backoff_ms(3), Some(6_000));
        assert_eq!(backoff_ms(4), Some(9_000));
        assert_eq!(backoff_ms(5), None);
        assert_eq!(backoff_ms(2).map(|wait| wait / STEP_MS), Some(1));
        assert_eq!(backoff_ms(4).map(|wait| wait / STEP_MS), Some(3));
    }

    #[tokio::test]
    async fn safe_failures_wait_three_six_and_nine_seconds_then_exhaust() {
        let (_dir, mut db) = database().await;
        let admission = reschedule(&mut db, &failure("c1", "L1", "A1", "A2"), 1_000)
            .await
            .unwrap();
        let (retry_id, number, after) = scheduled(admission);
        assert_eq!((number, after), (2, 4_000));
        assert!(
            claim_next(&mut db, OWNER, 3_999, LEASE_MS)
                .await
                .unwrap()
                .is_none()
        );
        let claim = claim_next(&mut db, OWNER, 4_000, LEASE_MS)
            .await
            .unwrap()
            .expect("the first wait is due");
        assert_eq!(
            (claim.retry_id.as_str(), claim.attempt_id.as_str()),
            (retry_id.as_str(), "A2")
        );
        assert_eq!((claim.attempt_number, claim.claim_expires_ms), (2, 34_000));

        let (again, number, after) = scheduled(
            reschedule(&mut db, &failure("c1", "L1", "A2", "A3"), 4_000)
                .await
                .unwrap(),
        );
        assert_eq!(
            (again.as_str(), number, after),
            (retry_id.as_str(), 3, 10_000)
        );
        assert!(
            claim_next(&mut db, OWNER, 9_999, LEASE_MS)
                .await
                .unwrap()
                .is_none()
        );
        let claim = claim_next(&mut db, OWNER, 10_000, LEASE_MS)
            .await
            .unwrap()
            .expect("the second wait is due");
        assert_eq!((claim.attempt_id.as_str(), claim.attempt_number), ("A3", 3));

        let (_, number, after) = scheduled(
            reschedule(&mut db, &failure("c1", "L1", "A3", "A4"), 10_000)
                .await
                .unwrap(),
        );
        assert_eq!((number, after), (4, 19_000));
        let claim = claim_next(&mut db, OWNER, 19_000, LEASE_MS)
            .await
            .unwrap()
            .expect("the last allowed wait is due");
        assert_eq!((claim.attempt_id.as_str(), claim.attempt_number), ("A4", 4));

        assert_eq!(
            reschedule(&mut db, &failure("c1", "L1", "A4", "A5"), 20_000)
                .await
                .unwrap(),
            Admission::Exhausted
        );
        let journal = read(&mut db, Scope::Worker.key(), "L1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(journal.state, State::Settled);
        assert_eq!(journal.outcome, Some(Outcome::Exhausted));
        assert_eq!(journal.attempt_id, "A4");
        assert!(
            claim_next(&mut db, OWNER, 20_000, LEASE_MS)
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(
            reschedule(&mut db, &failure("c1", "L1", "A4", "A5"), 21_000)
                .await
                .unwrap(),
            Admission::Stale
        );
        assert!(
            !settle(&mut db, &claim, Outcome::Abandoned, 21_000)
                .await
                .unwrap_or(false)
        );
    }

    #[tokio::test]
    async fn a_stale_owner_cannot_settle_or_mint_a_successor() {
        let (_dir, mut db) = database().await;
        let (retry_id, _, _) = scheduled(
            reschedule(&mut db, &failure("c1", "L1", "A1", "A2"), 1_000)
                .await
                .unwrap(),
        );
        let claim = claim_next(&mut db, OWNER, 4_000, LEASE_MS)
            .await
            .unwrap()
            .unwrap();
        let forged = Claim {
            claim_owner: "owner-2".into(),
            ..claim.clone()
        };
        assert!(
            !settle(&mut db, &forged, Outcome::Succeeded, 4_100)
                .await
                .unwrap()
        );
        let moved = Claim {
            attempt_id: "A9".into(),
            ..claim.clone()
        };
        assert!(
            !settle(&mut db, &moved, Outcome::Succeeded, 4_100)
                .await
                .unwrap()
        );
        // A duplicate callback for the replaced attempt mints nothing.
        assert_eq!(
            reschedule(&mut db, &failure("c1", "L1", "A1", "A2"), 4_100)
                .await
                .unwrap(),
            Admission::Stale
        );
        assert!(
            settle(&mut db, &claim, Outcome::Succeeded, 4_200)
                .await
                .unwrap()
        );
        assert!(
            !settle(&mut db, &claim, Outcome::Succeeded, 4_300)
                .await
                .unwrap()
        );
        assert_eq!(
            reschedule(&mut db, &failure("c1", "L1", "A2", "A3"), 4_300)
                .await
                .unwrap(),
            Admission::Stale
        );
        assert!(
            claim_exact(&mut db, &retry_id, "A2", OWNER, 4_300, LEASE_MS)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn an_exact_claim_never_takes_another_operations_work() {
        let (_dir, mut db) = database().await;
        let (first, _, _) = scheduled(
            reschedule(&mut db, &failure("c1", "L1", "A1", "A2"), 1_000)
                .await
                .unwrap(),
        );
        let (second, _, _) = scheduled(
            reschedule(&mut db, &failure("c2", "L2", "B1", "B2"), 1_000)
                .await
                .unwrap(),
        );
        assert!(
            claim_exact(&mut db, &first, "B2", OWNER, 4_000, LEASE_MS)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            claim_exact(&mut db, &second, "A2", OWNER, 4_000, LEASE_MS)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            claim_exact(&mut db, &first, "A2", OWNER, 3_999, LEASE_MS)
                .await
                .unwrap()
                .is_none()
        );
        let claim = claim_exact(&mut db, &first, "A2", OWNER, 4_000, LEASE_MS)
            .await
            .unwrap()
            .expect("the waiter claims exactly its own successor");
        assert_eq!(
            (claim.logical_id.as_str(), claim.attempt_id.as_str()),
            ("L1", "A2")
        );
        assert!(
            claim_exact(&mut db, &first, "A2", "owner-2", 4_000, LEASE_MS)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            claim_next(&mut db, "owner-3", 4_000, LEASE_MS)
                .await
                .unwrap()
                .is_some_and(|other| other.logical_id == "L2")
        );
        assert!(
            claim_exact(&mut db, &first, "A2", OWNER, 4_000, LEASE_MS)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn a_later_turn_cannot_overtake_its_conversation_but_another_proceeds() {
        let (_dir, mut db) = database().await;
        // The earlier turn waits until 4s; the later one is due at 3s.
        let (first, _, _) = scheduled(
            reschedule(&mut db, &failure("c1", "L1", "A1", "A2"), 1_000)
                .await
                .unwrap(),
        );
        scheduled(
            reschedule(&mut db, &failure("c1", "L2", "B1", "B2"), 0)
                .await
                .unwrap(),
        );
        scheduled(
            reschedule(&mut db, &failure("c2", "L3", "C1", "C2"), 0)
                .await
                .unwrap(),
        );

        let other = claim_next(&mut db, OWNER, 3_000, LEASE_MS)
            .await
            .unwrap()
            .expect("another conversation proceeds");
        assert_eq!(other.logical_id, "L3");
        assert!(
            claim_next(&mut db, OWNER, 3_000, LEASE_MS)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            claim_exact(&mut db, &first, "A3", OWNER, 3_000, LEASE_MS)
                .await
                .unwrap()
                .is_none()
        );

        let earlier = claim_next(&mut db, OWNER, 4_000, LEASE_MS)
            .await
            .unwrap()
            .expect("the earlier turn is due");
        assert_eq!(
            (earlier.logical_id.as_str(), earlier.attempt_id.as_str()),
            ("L1", "A2")
        );
        assert!(
            claim_next(&mut db, OWNER, 4_000, LEASE_MS)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            settle(&mut db, &earlier, Outcome::Succeeded, 4_100)
                .await
                .unwrap()
        );
        let later = claim_next(&mut db, OWNER, 4_100, LEASE_MS)
            .await
            .unwrap()
            .expect("the later turn follows once the earlier one settles");
        assert_eq!(later.logical_id, "L2");
    }

    #[tokio::test]
    async fn restart_parks_every_unfinished_wait_and_only_an_exact_resume_readmits() {
        let (_dir, mut db) = database().await;
        scheduled(
            reschedule(&mut db, &failure("c1", "L1", "A1", "A2"), 1_000)
                .await
                .unwrap(),
        );
        scheduled(
            reschedule(&mut db, &failure("c2", "L2", "B1", "B2"), 1_000)
                .await
                .unwrap(),
        );
        let claimed = claim_next(&mut db, OWNER, 4_000, LEASE_MS)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(claimed.logical_id, "L1");
        assert_eq!(park(&mut db, 5_000).await.unwrap(), 2);

        assert!(
            claim_next(&mut db, OWNER, 6_000, LEASE_MS)
                .await
                .unwrap()
                .is_none()
        );
        let parked = read(&mut db, Scope::Worker.key(), "L1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(parked.state, State::Parked);
        assert_eq!(parked.claim_owner, None);
        assert_eq!(parked.attempt_number, 2);
        assert_eq!(parked.not_before_ms, 4_000);

        assert!(
            !resume(&mut db, Scope::Worker.key(), "L1", "A1", 6_000)
                .await
                .unwrap()
        );
        assert!(
            resume(&mut db, Scope::Worker.key(), "L1", "A2", 6_000)
                .await
                .unwrap()
        );
        assert!(
            !resume(&mut db, Scope::Worker.key(), "L1", "A2", 6_100)
                .await
                .unwrap()
        );
        let resumed = claim_next(&mut db, OWNER, 6_100, LEASE_MS)
            .await
            .unwrap()
            .expect("the resumed wait keeps its own budget and schedule");
        assert_eq!(
            (resumed.attempt_id.as_str(), resumed.attempt_number),
            ("A2", 2)
        );
        assert!(
            !resume(&mut db, Scope::Worker.key(), "L1", "A2", 6_200)
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn a_parked_wait_does_not_block_a_newly_admitted_turn() {
        let (_dir, mut db) = database().await;
        scheduled(
            reschedule(&mut db, &failure("c1", "L1", "A1", "A2"), 1_000)
                .await
                .unwrap(),
        );
        assert_eq!(park(&mut db, 2_000).await.unwrap(), 1);
        // The user's next turn in the same conversation is admitted and may retry
        // while the parked wait stays behind its own exact resume.
        let (next, _, _) = scheduled(
            reschedule(&mut db, &failure("c1", "L2", "B1", "B2"), 2_000)
                .await
                .unwrap(),
        );
        let claim = claim_exact(&mut db, &next, "B2", OWNER, 5_000, LEASE_MS)
            .await
            .unwrap()
            .expect("a parked wait is not live work");
        assert_eq!(claim.logical_id, "L2");
        assert!(
            settle(&mut db, &claim, Outcome::Succeeded, 5_100)
                .await
                .unwrap()
        );
        let parked = read(&mut db, Scope::Worker.key(), "L1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(parked.state, State::Parked);
        assert!(
            claim_next(&mut db, OWNER, 5_200, LEASE_MS)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn stop_ends_a_wait_in_any_unsettled_state() {
        let (_dir, mut db) = database().await;
        scheduled(
            reschedule(&mut db, &failure("c1", "L1", "A1", "A2"), 1_000)
                .await
                .unwrap(),
        );
        let (retry_id, _, _) = scheduled(
            reschedule(&mut db, &failure("c2", "L2", "B1", "B2"), 1_000)
                .await
                .unwrap(),
        );
        let claim = claim_exact(&mut db, &retry_id, "B2", OWNER, 4_000, LEASE_MS)
            .await
            .unwrap()
            .unwrap();

        assert!(
            cancel(&mut db, Scope::Worker.key(), "L2", 4_050)
                .await
                .unwrap()
        );
        assert!(
            claim_exact(&mut db, &retry_id, "B2", "owner-2", 4_050, LEASE_MS)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            !settle(&mut db, &claim, Outcome::Succeeded, 4_060)
                .await
                .unwrap()
        );
        assert!(
            !cancel(&mut db, Scope::Worker.key(), "L2", 4_060)
                .await
                .unwrap()
        );
        let journal = read(&mut db, Scope::Worker.key(), "L2")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(journal.state, State::Settled);
        assert_eq!(journal.outcome, Some(Outcome::Cancelled));

        // A Stop that wins the race leaves the claimer nothing to settle.
        assert!(
            cancel(&mut db, Scope::Worker.key(), "L1", 4_070)
                .await
                .unwrap()
        );
        assert!(
            claim_next(&mut db, OWNER, 4_070, LEASE_MS)
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(
            reschedule(&mut db, &failure("c1", "L1", "A2", "A3"), 4_080)
                .await
                .unwrap(),
            Admission::Stale
        );
    }

    #[tokio::test]
    async fn an_expired_lease_grants_no_dispatch_authority() {
        let (_dir, mut db) = database().await;
        let (retry_id, _, _) = scheduled(
            reschedule(&mut db, &failure("c1", "L1", "A1", "A2"), 1_000)
                .await
                .unwrap(),
        );
        let claim = claim_exact(&mut db, &retry_id, "A2", OWNER, 4_000, 500)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(claim.claim_expires_ms, 4_500);
        assert!(!claim.expired(4_499));
        assert!(claim.expired(4_500));
        // The wait stays owned: nobody relaunches it behind the same attempt.
        assert!(
            claim_next(&mut db, "owner-2", 9_000, LEASE_MS)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            claim_exact(&mut db, &retry_id, "A2", "owner-2", 9_000, LEASE_MS)
                .await
                .unwrap()
                .is_none()
        );
        // Settlement still records the truth the expired lease could not act on.
        assert!(
            settle(&mut db, &claim, Outcome::Abandoned, 9_000)
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn startup_recovery_parks_the_journal_before_anything_is_offered() {
        let (dir, mut db) = database().await;
        scheduled(
            reschedule(&mut db, &failure("c1", "L1", "A1", "A2"), 1_000)
                .await
                .unwrap(),
        );
        claim_next(&mut db, OWNER, 4_000, LEASE_MS)
            .await
            .unwrap()
            .unwrap();
        drop(db);
        let mut recovery = super::super::connect_sqlite(
            &dir.path().join("host.sqlite3"),
            super::super::Policy::ServiceStartup,
        )
        .await
        .unwrap();
        park(&mut recovery, 4_100).await.unwrap();
        drop(recovery);
        let db = super::super::connect_sqlite(
            &dir.path().join("host.sqlite3"),
            super::super::Policy::ServiceStartup,
        )
        .await
        .unwrap();
        let mut db = db;
        let journal = read(&mut db, Scope::Worker.key(), "L1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(journal.state, State::Parked);
        assert_eq!(journal.claim_owner, None);
    }
}
