//! Retries only Host failures that prove the runtime never started.
use super::turn;
use crate::db::{self, Policy, activity::now, dispatch_retry as journal};
use sakti_protocol::ConversationScope;
use sakti_runtime_contract::RunErrorCode as E;
use std::{path::PathBuf, time::Duration};
use tokio::sync::watch;
use uuid::Uuid;

tokio::task_local! {
    pub(super) static DISPATCH_DEADLINE_MS: Option<u64>;
}

pub(crate) fn check_dispatch_deadline() -> Result<(), E> {
    if DISPATCH_DEADLINE_MS
        .try_with(|deadline| deadline.is_some_and(|deadline| now() >= deadline))
        .unwrap_or(false)
    {
        Err(E::Cancelled)
    } else {
        Ok(())
    }
}

pub(super) struct LaunchRetry {
    db: PathBuf,
    target: Option<(ConversationScope, String, String)>,
    attempt: String,
    owner: String,
    claim: Option<journal::Claim>,
    scheduled: bool,
}

impl LaunchRetry {
    pub(super) fn new(
        db: PathBuf,
        target: Option<(ConversationScope, String, String)>,
        operation: &str,
    ) -> Self {
        Self {
            db,
            target,
            attempt: operation.into(),
            owner: Uuid::new_v4().to_string(),
            claim: None,
            scheduled: false,
        }
    }

    pub(super) async fn wait(
        &mut self,
        stop: watch::Receiver<bool>,
        shutdown: watch::Receiver<bool>,
    ) -> Result<(), E> {
        let Some((scope, conversation, operation)) = &self.target else {
            return Err(E::StartupBusy);
        };
        let successor = Uuid::new_v4().to_string();
        let failure = journal::Failure {
            scope: scope.as_str(),
            conversation,
            logical_id: operation,
            attempt_id: &self.attempt,
            successor: &successor,
            code: "startup_busy",
        };
        let admission = db::write_sqlite(&self.db, Policy::Delivery, async |db| {
            journal::reschedule(db, &failure, now()).await
        })
        .await
        .map_err(store_error)?;
        let (retry_id, attempt, not_before_ms) = match admission {
            journal::Admission::Scheduled {
                retry_id,
                attempt_number,
                not_before_ms,
            } => (retry_id, attempt_number, not_before_ms),
            journal::Admission::Exhausted => {
                self.claim = None;
                self.scheduled = false;
                return Err(E::StartupBusy);
            }
            journal::Admission::Stale => return Err(E::Cancelled),
        };
        self.scheduled = true;
        self.claim = None;
        turn::wait_for_launch_retry(
            operation,
            attempt - 1,
            not_before_ms,
            stop.clone(),
            shutdown.clone(),
        )
        .await?;
        // The SQL due fence uses the persisted wall clock. A backwards clock
        // change settles the attempt safely instead of starting it early.
        let claim = db::write_sqlite(&self.db, Policy::Delivery, async |db| {
            journal::claim_exact(db, &retry_id, &successor, &self.owner, now(), 60_000).await
        })
        .await
        .map_err(store_error)?
        .ok_or(E::Cancelled)?;
        self.attempt = successor;
        self.claim = Some(claim);
        if *stop.borrow() || *shutdown.borrow() {
            return Err(E::Cancelled);
        }
        self.check_claim()
    }

    pub(super) fn check_claim(&self) -> Result<(), E> {
        if self
            .claim
            .as_ref()
            .is_some_and(|claim| claim.expired(now()))
        {
            Err(E::Cancelled)
        } else {
            Ok(())
        }
    }

    pub(super) fn deadline(&self) -> Option<u64> {
        self.claim.as_ref().map(|claim| claim.claim_expires_ms)
    }

    pub(super) async fn finish(&self, success: bool, shutting_down: bool) {
        let Some((scope, _, operation)) = &self.target else {
            return;
        };
        if !self.scheduled || shutting_down {
            return;
        }
        let result = db::write_sqlite(&self.db, Policy::Delivery, async |db| match &self.claim {
            Some(claim) => {
                let outcome = if success {
                    journal::Outcome::Succeeded
                } else {
                    journal::Outcome::Abandoned
                };
                journal::settle(db, claim, outcome, now()).await
            }
            None => journal::cancel(db, scope.as_str(), operation, now()).await,
        })
        .await;
        if let Err(error) = result {
            let _ = store_error(error);
        }
    }
}

pub(super) fn remaining(not_before_ms: u64) -> Duration {
    Duration::from_millis(not_before_ms.saturating_sub(now()))
}

fn store_error(error: reylo::sqlx::Error) -> E {
    tracing::error!(event = "host_dispatch_retry_store_failed", %error);
    E::StartupBusy
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stop_during_launch_retry_cancels_the_wait_and_persists_the_outcome() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("host.sqlite3");
        std::fs::File::create(&path).unwrap();
        db::migrate::prepare(&path).await.unwrap();
        let mut retry = LaunchRetry::new(
            path.clone(),
            Some((ConversationScope::Plan, "captain".into(), "turn".into())),
            "initial-attempt",
        );
        let (stop, rx) = watch::channel(false);
        let (_shutdown, shutdown_rx) = watch::channel(false);
        let task = tokio::spawn(async move {
            let result = retry.wait(rx, shutdown_rx).await;
            retry.finish(false, false).await;
            result
        });
        let mut db = db::connect_sqlite(&path, Policy::Observation)
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            while journal::read(&mut db, "plan", "turn")
                .await
                .unwrap()
                .is_none()
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        stop.send_replace(true);
        assert_eq!(task.await.unwrap(), Err(E::Cancelled));
        let row = journal::read(&mut db, "plan", "turn")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.state, journal::State::Settled);
        assert_eq!(row.outcome, Some(journal::Outcome::Cancelled));
    }
}
