//! Mission Build -> Verify -> In Review. Host owns migration, boot parking and the
//! Build audit barrier; this pump never clears resume_required or approves a merge.
mod chat;
pub(crate) mod check;
pub(crate) mod codemode;
use crate::harnesses::codedb::evidence;
mod git;
mod http;
mod native;
mod recovery;
mod review;
mod snapshot_read;
mod store;

use std::{path::PathBuf, sync::Arc, time::Duration};

use serde::Serialize;
use tokio::sync::watch;
use uuid::Uuid;

use crate::lifecycle_contract::RequestId;
pub(crate) use http::router;
pub(crate) use review::{Capture, Ports, ReviewPort, ReviewRequest, ReworkPort, ReworkRequest};
pub(crate) use snapshot_read::{SnapshotGrant, SnapshotRead};

#[cfg(test)]
pub(crate) use store::SCHEMA;
#[cfg(test)]
pub(crate) const CHAT_SCHEMA: &str = include_str!("../../../tests/fixtures/schema/verify-chat.sql");
#[cfg(test)]
pub(crate) const CHECK_SCHEMA: &str =
    include_str!("../../../tests/fixtures/schema/verify-checks.sql");
use store::Snapshot;

#[derive(Clone)]
pub(crate) struct Service {
    root: Arc<PathBuf>,
    ports: Ports,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fault(&'static str);
type Res<T> = Result<T, Fault>;
const DB: Fault = Fault("store_unavailable");
const STALE: Fault = Fault("stale_state");
const INVALID: Fault = Fault("invalid_request");

impl From<reylo::sqlx::Error> for Fault {
    fn from(_: reylo::sqlx::Error) -> Self {
        DB
    }
}

impl From<serde_json::Error> for Fault {
    fn from(_: serde_json::Error) -> Self {
        DB
    }
}

fn id(s: &str) -> bool {
    Uuid::try_parse(s).is_ok_and(|u| {
        u.get_version_num() == 4 && u.get_variant() == uuid::Variant::RFC4122 && u.to_string() == s
    })
}

fn uuid() -> String {
    Uuid::new_v4().to_string()
}

pub(crate) async fn open(root: PathBuf, ports: Ports) -> Result<Service, String> {
    if !tokio::fs::canonicalize(&root)
        .await
        .is_ok_and(|p| p == root)
    {
        return Err(DB.0.into());
    }
    // Called once at startup. Even a queued intent needs renewed authorization.
    let mut db = crate::db::connect_sqlite(&root.join("host.sqlite3"), crate::db::Policy::Delivery)
        .await
        .map_err(|_| DB.0)?;
    reylo::sqlx::query(
        "UPDATE verify_runs SET state='interrupted',error_code='host_interrupted',
         dispatch=CASE state WHEN 'queued' THEN 'not_dispatched' ELSE 'dispatched' END
         WHERE state IN ('queued','running')",
    )
    .execute(&mut db)
    .await
    .map_err(|_| DB.0)?;
    Ok(Service {
        root: Arc::new(root),
        ports,
    })
}

#[derive(Clone, Serialize)]
enum Action {
    Resume,
    Retry {
        review_id: String,
    },
    Rework {
        review_id: String,
        direction: String,
    },
}

impl Action {
    fn review_id(&self) -> Option<&str> {
        match self {
            Self::Resume => None,
            Self::Retry { review_id } | Self::Rework { review_id, .. } => Some(review_id),
        }
    }
}

fn stopped(stop: &watch::Receiver<bool>) -> bool {
    *stop.borrow() || stop.has_changed().is_err()
}

impl Service {
    async fn view(&self, mission: &str) -> Res<serde_json::Value> {
        use reylo::sqlx::Connection as _;

        let mut db = crate::db::connect_sqlite(
            &self.root.join("host.sqlite3"),
            crate::db::Policy::Observation,
        )
        .await?;
        let mut tx = db.begin().await?;
        let value = store::view(&mut tx, mission).await?;
        tx.commit().await?;
        Ok(value)
    }

    async fn read<T>(
        &self,
        op: impl AsyncFnOnce(&mut reylo::sqlx::SqliteConnection) -> Res<T>,
    ) -> Res<T> {
        use reylo::sqlx::Connection as _;

        let mut db =
            crate::db::connect_sqlite(&self.root.join("host.sqlite3"), crate::db::Policy::Delivery)
                .await?;
        let mut tx = db.begin().await?;
        let result = op(&mut tx).await?;
        tx.commit().await?;
        Ok(result)
    }

    async fn write<T>(
        &self,
        op: impl AsyncFnOnce(&mut reylo::sqlx::SqliteConnection) -> Res<T>,
    ) -> Res<T> {
        crate::db::write_sqlite_with(
            &self.root.join("host.sqlite3"),
            crate::db::Policy::Delivery,
            op,
        )
        .await
    }

    async fn snapshot(&self, mission: &str) -> Res<Option<Snapshot>> {
        self.read(async |db| store::load_sqlx(db, mission).await)
            .await
    }

    pub(crate) async fn resume(&self, mission_id: &str, request_id: &str) -> Result<(), String> {
        self.command(
            mission_id.into(),
            RequestId {
                request_id: request_id.into(),
            },
            Action::Resume,
        )
        .await
        .map(|_| ())
        .map_err(|e| e.0.into())
    }

    async fn command(&self, mission: String, request: RequestId, action: Action) -> Res<bool> {
        if !id(&mission) || !id(&request.request_id) || action.review_id().is_some_and(|s| !id(s)) {
            return Err(INVALID);
        }
        let intent = store::Intent {
            mission,
            request,
            action,
        };
        let Some(before) = self
            .read(async |db| intent.preflight_sqlx(db).await)
            .await?
        else {
            return Ok(false);
        };
        // Resume can be a durable no-op (e.g. boot between last receipt and queue).
        // Never contact a runtime from a command, even when the gate is open.
        let (_keep, stop) = watch::channel(false);
        let unchanged = match &before {
            None => true,
            Some(s) => git::inspect(&self.root, s, &stop)
                .await
                .is_ok_and(|p| s.matches(&p)),
        };
        // Production Code Mode retries, including Mission Resume, use the
        // very same exact-attempt proof/claim as the workspace route. A
        // custom structured-only port retains its historical fixture contract.
        if self.ports.codemode.is_some()
            && matches!(&intent.action, Action::Resume | Action::Retry { .. })
            && let Some(s) = before.as_ref()
            && s.run.as_ref().is_some_and(|r| !r.leader)
        {
            return self.recover_command(intent, s.clone(), unchanged).await;
        }
        self.write(async |db| intent.apply_sqlx(db, before, unchanged).await)
            .await?
    }

    pub(crate) async fn run_pending(&self, mut stop: watch::Receiver<bool>) -> Result<(), String> {
        while !stopped(&stop) {
            let missions = self
                .read(async |db| store::pending_sqlx(db).await)
                .await
                .map_err(|e| e.0)?;
            for m in missions {
                if stopped(&stop) {
                    return Ok(());
                }
                if let Err(e) = self.tick(&m, &stop).await {
                    tracing::error!(event = "verify_pump_failed", mission_id = %m, code = e.0);
                    return Err(e.0.into());
                }
            }
            tokio::select! {
                _ = stop.changed() => (),
                _ = tokio::time::sleep(Duration::from_millis(750)) => (),
            }
        }
        Ok(())
    }

    /// One competing claimant may win. No transaction or lock spans Git or ACP.
    pub(crate) async fn tick(&self, mission: &str, stop: &watch::Receiver<bool>) -> Res<()> {
        match self.advance(mission, stop).await {
            Err(STALE) => Ok(()),
            result => result,
        }
    }

    async fn advance(&self, mission: &str, stop: &watch::Receiver<bool>) -> Res<()> {
        let Some(mut s) = self.snapshot(mission).await? else {
            return Ok(());
        };
        if stopped(stop) || s.gate.parked {
            return Ok(());
        }
        if s.ready() {
            if s.ledger.is_none() {
                return Ok(());
            }
            let observation = git::inspect(&self.root, &s, stop).await;
            if stopped(stop) {
                return Ok(());
            }
            self.write(async |db| store::queue_sqlx(db, &s, observation).await)
                .await?;
            s = self.snapshot(mission).await?.ok_or(STALE)?;
        }
        if !s.queued() || stopped(stop) {
            return Ok(());
        }
        let pins = git::inspect(&self.root, &s, stop).await;
        if stopped(stop) {
            return Ok(());
        }
        let pins = match pins {
            Ok(p) if s.matches(&p) => p,
            _ => {
                let review_id = s.gate.review.clone();
                self.write(async |db| store::invalidate_sqlx(db, &s).await)
                    .await?;
                tracing::warn!(
                    event = "verify_inputs_invalidated",
                    mission_id = mission,
                    review_id = review_id.as_deref()
                );
                return Ok(());
            }
        };
        let claim = s.clone();
        self.write(async |db| store::claim_sqlx(db, &claim).await)
            .await?;
        let run = s.run.as_mut().ok_or(DB)?;
        run.state = "running".into();
        let attempt_id = run.id.clone();
        let review_id = s.gate.review.clone();
        let build_id = s.gate.build.clone();
        let role = if run.leader { "leader" } else { "reviewer" };
        tracing::info!(event = "verify_attempt_started", mission_id = mission, %build_id,
            review_id = review_id.as_deref(), %attempt_id, role, round = s.gate.round);
        let outcome = review::execute(self, &s, pins, stop).await;
        let interrupted = stopped(stop);
        let current = !interrupted
            && git::inspect(&self.root, &s, stop)
                .await
                .is_ok_and(|p| s.matches(&p));
        let shutdown = stopped(stop);
        let terminal = self
            .write(async |db| {
                store::finish_sqlx(&mut *db, &s, outcome, current, shutdown).await?;
                let run_id = &s.run.as_ref().ok_or(DB)?.id;
                Ok(
                    reylo::sqlx::query_as::<_, (String, Option<String>, Option<String>)>(
                        "SELECT state,error_code,dispatch FROM verify_runs WHERE run_id=?",
                    )
                    .bind(run_id)
                    .fetch_one(db)
                    .await,
                )
            })
            .await?;
        let Ok((state, code, dispatch)) = terminal else {
            tracing::error!(event = "verify_outcome_unavailable", mission_id = mission,
                %attempt_id, code = "store_unavailable");
            return Ok(());
        };
        if let Some(code) = code {
            tracing::warn!(event = "verify_attempt_finished", mission_id = mission, %build_id,
                review_id = review_id.as_deref(), %attempt_id, role, %state, %code, dispatch = dispatch.as_deref());
        } else {
            tracing::info!(event = "verify_attempt_finished", mission_id = mission, %build_id,
                review_id = review_id.as_deref(), %attempt_id, role, %state, dispatch = dispatch.as_deref());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
