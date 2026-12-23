//! Shared Mission status and explicit restart recovery.
use std::{path::PathBuf, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path as Route, State, rejection::JsonRejection},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use reylo::sqlx::{self, Connection as _, SqliteConnection};
use serde_json::json;
use tokio::sync::{Mutex, watch};
use uuid::{Uuid, Variant};

use crate::{
    db,
    lifecycle_contract::{BuildKey, Phase, PhaseSnapshot, RequestId},
    mission_verify, worker_execution, worker_integration,
};

#[rustfmt::skip]
#[allow(dead_code, reason = "Reylo generates additional query methods")]
#[allow(clippy::clone_on_copy, reason = "Reylo 0.13 clones borrowed query parameters")]
mod queries;

#[derive(Clone)]
pub(crate) struct Lifecycle {
    root: Arc<PathBuf>,
    workers: worker_execution::Service,
    integration: worker_integration::Service,
    verify: mission_verify::Service,
    audited: watch::Receiver<bool>,
    resume_lock: Arc<Mutex<()>>,
}

impl Lifecycle {
    pub(crate) fn new(
        root: PathBuf,
        workers: worker_execution::Service,
        integration: worker_integration::Service,
        verify: mission_verify::Service,
        audited: watch::Receiver<bool>,
    ) -> Self {
        Self {
            root: Arc::new(root),
            workers,
            integration,
            verify,
            audited,
            resume_lock: Arc::default(),
        }
    }

    async fn db(&self) -> Result<SqliteConnection, Error> {
        Ok(db::connect_sqlite(
            &self.root.join("host.sqlite3"),
            db::Policy::ApprovalOrLifecycle,
        )
        .await?)
    }
}

#[derive(Debug)]
enum Error {
    Invalid,
    NoMission,
    NoBuild,
    Stale,
    Store,
}

impl From<sqlx::Error> for Error {
    fn from(_: sqlx::Error) -> Self {
        Self::Store
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, code) = match self {
            Self::Invalid => (StatusCode::BAD_REQUEST, "invalid_request"),
            Self::NoMission => (StatusCode::NOT_FOUND, "mission_not_found"),
            Self::NoBuild => (StatusCode::NOT_FOUND, "build_not_found"),
            Self::Stale => (StatusCode::CONFLICT, "stale_state"),
            Self::Store => (StatusCode::SERVICE_UNAVAILABLE, "store_unavailable"),
        };
        response(status, json!({"code":code}))
    }
}

fn response(status: StatusCode, body: serde_json::Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

fn id(value: &str) -> Result<(), Error> {
    let parsed = Uuid::try_parse(value).map_err(|_| Error::Invalid)?;
    if parsed.get_variant() != Variant::RFC4122
        || parsed.get_version_num() != 4
        || parsed.to_string() != value
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

async fn snapshot(db: &mut SqliteConnection, mission: &str) -> Result<PhaseSnapshot, Error> {
    let row = queries::get_lifecycle::Query {
        mission_id: mission,
    }
    .run(db)
    .await?
    .ok_or(Error::NoMission)?;
    let build_id = row.build_id.ok_or(Error::NoBuild)?;
    let phase = match row.phase.as_str() {
        "build" => Phase::Build,
        "verify" => Phase::Verify,
        "in_review" => Phase::InReview,
        "done" => Phase::Done,
        _ => return Err(Error::Store),
    };
    Ok(PhaseSnapshot {
        build: BuildKey {
            mission_id: mission.to_owned(),
            build_id,
            spec_revision: u32::try_from(row.revision.ok_or(Error::Store)?)
                .map_err(|_| Error::Store)?,
        },
        phase,
        round: u32::try_from(row.round).map_err(|_| Error::Store)?,
        version: u64::try_from(row.version).map_err(|_| Error::Store)?,
        review_id: row.review_id,
        blocker: row.blocker,
        resume_required: row.resume_required != 0,
    })
}

pub(crate) fn router(service: Lifecycle) -> Router {
    Router::new()
        .route("/v1/missions/{id}/lifecycle", get(current))
        .route("/v1/missions/{id}/resume-all", post(resume))
        .layer(DefaultBodyLimit::max(32 * 1024))
        .with_state(service)
}

async fn current(
    State(service): State<Lifecycle>,
    Route(mission): Route<String>,
) -> Result<Response, Error> {
    id(&mission)?;
    let result = snapshot(&mut service.db().await?, &mission).await?;
    Ok(response(StatusCode::OK, json!(result)))
}

async fn resume(
    State(service): State<Lifecycle>,
    Route(mission): Route<String>,
    request: Result<Json<RequestId>, JsonRejection>,
) -> Result<Response, Error> {
    let Json(request) = request.map_err(|_| Error::Invalid)?;
    id(&mission)?;
    id(&request.request_id)?;
    let mut audited = service.audited.clone();
    tokio::time::timeout(Duration::from_secs(10), async {
        audited.wait_for(|ready| *ready).await.map(|_| ())
    })
    .await
    .map_err(|_| Error::Store)?
    .map_err(|_| Error::Store)?;
    let _lock = service.resume_lock.lock().await;
    let Some(state) = reserve(&service, &mission, &request.request_id).await? else {
        return Ok(response(StatusCode::OK, json!(request)));
    };

    service
        .workers
        .resume(&mission, &request.request_id)
        .await
        .map_err(|_| Error::Store)?;
    if state.resume_required {
        service
            .integration
            .resume(mission.clone(), request.clone())
            .await
            .map_err(|_| Error::Store)?;
    }
    service
        .verify
        .resume(&mission, &request.request_id)
        .await
        .map_err(|_| Error::Store)?;
    complete(&service, &state.build, &request.request_id).await?;
    Ok(response(StatusCode::ACCEPTED, json!(request)))
}

async fn reserve(
    service: &Lifecycle,
    mission_id: &str,
    request_id: &str,
) -> Result<Option<PhaseSnapshot>, Error> {
    let mut db = service.db().await?;
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let existing = queries::get_resume::Query {
        mission_id,
        request_id,
    }
    .run(&mut *tx)
    .await?;
    if existing.as_ref().is_some_and(|row| row.completed != 0) {
        tx.rollback().await?;
        return Ok(None);
    }
    let state = snapshot(&mut tx, mission_id).await?;
    let build_id = state.build.build_id.as_str();
    if matches!(state.phase, Phase::InReview | Phase::Done)
        || existing.is_some_and(|row| row.build_id != build_id)
        || !(queries::is_build_ready::Query { build_id })
            .run(&mut *tx)
            .await?
            .ready
    {
        return Err(Error::Stale);
    }
    queries::reserve_resume::Query {
        mission_id,
        request_id,
        build_id,
    }
    .run(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some(state))
}

async fn complete(service: &Lifecycle, build: &BuildKey, request_id: &str) -> Result<(), Error> {
    let mut db = service.db().await?;
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let state = snapshot(&mut tx, &build.mission_id).await?;
    if state.build.build_id != build.build_id
        || matches!(state.phase, Phase::InReview | Phase::Done)
    {
        return Err(Error::Stale);
    }
    let build_id = build.build_id.as_str();
    let version = i64::try_from(state.version).map_err(|_| Error::Store)?;
    let unparked = queries::unpark_lifecycle::Query {
        build_id,
        version,
        round: i64::from(state.round),
    }
    .run(&mut *tx)
    .await?;
    // Rebind only the exact park and resume increments, in the same transaction.
    if unparked == 1 && version > 0 {
        queries::rebind_parked_adjustment::Query {
            build_id,
            previous_version: version - 1,
            resumed_version: version.checked_add(1).ok_or(Error::Store)?,
        }
        .run(&mut *tx)
        .await?;
    }
    queries::complete_resume::Query {
        mission_id: &build.mission_id,
        request_id,
    }
    .run(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}
