//! Shared Mission status and explicit restart recovery.
use std::{path::PathBuf, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path as Route, State, rejection::JsonRejection},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params,
};
use serde_json::json;
use tokio::sync::{Mutex, watch};
use uuid::{Uuid, Variant};

use crate::{
    lifecycle_contract::{BuildKey, Phase, PhaseSnapshot, RequestId},
    mission_verify, worker_execution, worker_integration,
};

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

    async fn db<T: Send + 'static>(
        &self,
        action: impl FnOnce(&mut Connection) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let root = self.root.clone();
        tokio::task::spawn_blocking(move || {
            let mut db = Connection::open_with_flags(
                root.join("host.sqlite3"),
                OpenFlags::SQLITE_OPEN_READ_WRITE,
            )?;
            db.busy_timeout(Duration::from_secs(5))?;
            db.pragma_update(None, "foreign_keys", true)?;
            action(&mut db)
        })
        .await
        .map_err(|_| Error::Store)?
    }
}

pub(crate) const SCHEMA: &str = "
CREATE TABLE mission_resumes (
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    request_id TEXT NOT NULL,
    build_id TEXT NOT NULL REFERENCES build_authorizations(build_id),
    completed INTEGER NOT NULL DEFAULT 0 CHECK(completed IN (0,1)),
    PRIMARY KEY(mission_id,request_id)
);";

pub(crate) fn park(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch("
        INSERT OR IGNORE INTO lifecycle_state(build_id,phase,round,version)
            SELECT build_id,'build',1,1 FROM mission_delivery_gate WHERE build_id IS NOT NULL;

        WITH required AS (
            SELECT build_id, json_extract(slice.value,'$.id') AS slice_id
            FROM slice_generations, json_each(graph,'$.slices') AS slice
            WHERE state='ready'
            UNION ALL
            SELECT build_id, json_extract(slice.value,'$.id')
            FROM lifecycle_rework, json_each(graph_json) AS slice
        )
        UPDATE lifecycle_state SET resume_required=1,version=version+1
        WHERE resume_required=0 AND (
            EXISTS(SELECT 1 FROM lifecycle_worker_attempts w WHERE w.build_id=lifecycle_state.build_id
               AND w.state IN ('starting','running','pausing','interrupted'))
            OR EXISTS(SELECT 1 FROM wi_operations i WHERE i.build_id=lifecycle_state.build_id
               AND i.state IN ('checking','applying','recovering'))
            OR EXISTS(SELECT 1 FROM verify_runs v JOIN lifecycle_reviews r USING(review_id)
               WHERE r.build_id=lifecycle_state.build_id AND v.state IN ('queued','running'))
            OR (phase='build' AND blocker IS NULL AND review_id IS NULL
                AND EXISTS(SELECT 1 FROM required WHERE required.build_id=lifecycle_state.build_id)
                AND NOT EXISTS(
                    SELECT 1 FROM required
                    WHERE required.build_id=lifecycle_state.build_id AND NOT EXISTS(
                        SELECT 1 FROM lifecycle_integrations i
                        JOIN lifecycle_current_workers w USING(build_id,slice_id,project_id,attempt_id)
                        WHERE i.build_id=required.build_id AND i.slice_id=required.slice_id
                    )
                )
            )
        );")
}

#[derive(Debug)]
enum Error {
    Invalid,
    NoMission,
    NoBuild,
    Stale,
    Store,
}

impl From<rusqlite::Error> for Error {
    fn from(_: rusqlite::Error) -> Self {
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

fn snapshot(db: &Connection, mission: String) -> Result<PhaseSnapshot, Error> {
    let mut query = db.prepare(
        "SELECT b.build_id,b.revision,COALESCE(s.phase,'build'),COALESCE(s.round,1),
           COALESCE(s.version,1),s.review_id,s.blocker,COALESCE(s.resume_required,0)
         FROM mission_approvals a
         LEFT JOIN mission_delivery_gate g USING(mission_id)
         LEFT JOIN build_authorizations b USING(mission_id,build_id)
         LEFT JOIN lifecycle_state s ON s.build_id=b.build_id WHERE a.mission_id=?",
    )?;
    let mut rows = query.query([&mission])?;
    let row = rows.next()?.ok_or(Error::NoMission)?;
    let build_id: String = row.get::<_, Option<String>>(0)?.ok_or(Error::NoBuild)?;
    let phase = match row.get_ref(2)?.as_str().map_err(|_| Error::Store)? {
        "build" => Phase::Build,
        "verify" => Phase::Verify,
        "in_review" => Phase::InReview,
        "done" => Phase::Done,
        _ => return Err(Error::Store),
    };
    Ok(PhaseSnapshot {
        build: BuildKey {
            mission_id: mission,
            build_id,
            spec_revision: row.get(1)?,
        },
        phase,
        round: row.get(3)?,
        version: row.get(4)?,
        review_id: row.get(5)?,
        blocker: row.get(6)?,
        resume_required: row.get(7)?,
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
    let result = service.db(move |db| snapshot(db, mission)).await?;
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
    let m = mission.clone();
    let r = request.request_id.clone();
    let Some((build, parked)) = service
        .db(move |db| {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let existing = tx.query_row(
            "SELECT build_id,completed FROM mission_resumes WHERE mission_id=? AND request_id=?",
            params![m,r],
            |row| Ok((row.get::<_, String>(0)?,row.get::<_,bool>(1)?)),
        ).optional()?;
            if matches!(existing, Some((_, true))) {
                return Ok(None);
            }
            let state = snapshot(&tx, m.clone())?;
            if matches!(state.phase, Phase::InReview | Phase::Done) {
                return Err(Error::Stale);
            }
            let build = state.build.build_id;
            if !tx.query_row(
                "SELECT state='ready' FROM build_authorizations WHERE build_id=?",
                [&build],
                |row| row.get::<_, bool>(0),
            )? {
                return Err(Error::Stale);
            }
            if existing.is_some_and(|(old, _)| old != build) {
                return Err(Error::Stale);
            }
            tx.execute(
            "INSERT OR IGNORE INTO mission_resumes(mission_id,request_id,build_id) VALUES(?,?,?)",
            params![m,r,build],
        )?;
            tx.commit()?;
            Ok(Some((build, state.resume_required)))
        })
        .await?
    else {
        return Ok(response(StatusCode::OK, json!(request)));
    };

    service
        .workers
        .resume(&mission, &request.request_id)
        .await
        .map_err(|_| Error::Store)?;
    if parked {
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
    let r = request.request_id.clone();
    service
        .db(move |db| {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let state = snapshot(&tx, mission.clone())?;
            if state.build.build_id != build || matches!(state.phase, Phase::InReview | Phase::Done)
            {
                return Err(Error::Stale);
            }
            tx.execute(
                "UPDATE lifecycle_state SET resume_required=0,version=version+1
             WHERE build_id=? AND version=? AND phase IN ('build','verify')
               AND round=? AND resume_required=1",
                params![build, state.version, state.round],
            )?;
            tx.execute(
                "UPDATE mission_resumes SET completed=1 WHERE mission_id=? AND request_id=?",
                params![mission, r],
            )?;
            tx.commit()?;
            Ok(())
        })
        .await?;
    Ok(response(StatusCode::ACCEPTED, json!(request)))
}
