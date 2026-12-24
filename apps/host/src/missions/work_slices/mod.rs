//! Public Work Slice projection and durable Worker reservation scheduler.
pub(crate) mod adjustment;
pub(crate) mod claims;
use crate::builds::graph;
#[cfg(test)]
mod race;
pub(crate) mod store;
pub(crate) mod toolkit;
pub(crate) mod trees;

use crate::{
    builds::{self, git},
    db,
};
use axum::{
    Json, Router,
    extract::{Path, State, rejection::PathRejection},
    http::{StatusCode as Status, header},
    response::{IntoResponse, Response},
    routing::get,
};
use reylo::sqlx::{self, Connection as _};
use serde::Serialize;
use serde_json::json;
use std::sync::Arc;
use store::{Lookup, Store};

#[derive(Clone)]
pub(crate) struct WorkSlices {
    store: Store,
    ports: builds::Ports,
    warm_indexes: Arc<std::sync::OnceLock<builds::WarmIndexes>>,
}

pub(crate) struct Scheduler {
    pub(crate) store: Store,
    pub(crate) ports: builds::Ports,
    pub(crate) warm_indexes: Arc<std::sync::OnceLock<builds::WarmIndexes>>,
}

/// Accept a stored graph exactly as the scheduler will read it back.
///
/// The launch boundary validates before persisting so an unauthorized or
/// unschedulable graph never becomes visible through the public projection.
fn stopping(stop: &git::Stop) -> bool {
    *stop.borrow() || stop.has_changed().is_err()
}

async fn idle(stop: &git::Stop) {
    tokio::select! {
        () = git::stopped(stop.clone()) => {},
        () = tokio::time::sleep(std::time::Duration::from_millis(500)) => {},
    }
}

pub(crate) fn router(service: WorkSlices) -> Router {
    Router::new()
        .route(
            "/v1/missions/{id}/work-slices",
            get(current)
                .fallback(|| async { error(Status::METHOD_NOT_ALLOWED, "invalid_request") }),
        )
        .with_state(service)
}

fn response(status: Status, body: impl Serialize) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

fn error(status: Status, code: &str) -> Response {
    response(status, json!({ "code": code }))
}

async fn current(
    State(service): State<WorkSlices>,
    path: Result<Path<String>, PathRejection>,
) -> Response {
    let Some(mid) = path.ok().and_then(|p| store::uuid(&p.0)) else {
        return error(Status::BAD_REQUEST, "invalid_request");
    };
    let result = async {
        let mut db =
            db::connect_sqlite(&service.store.0.join("host.sqlite3"), db::Policy::ChatRead).await?;
        let mut tx = db.begin().await?;
        let mut lookup = store::lookup_sqlx(&mut tx, &mid).await?;
        if let Lookup::Found(graph) = &mut lookup {
            store::project(&mut tx, &mid, graph).await?;
        }
        tx.commit().await?;
        Ok::<_, sqlx::Error>(lookup)
    }
    .await;
    match result {
        Ok(Lookup::Found(snapshot)) => response(Status::OK, snapshot),
        Ok(Lookup::MissingMission) => error(Status::NOT_FOUND, "mission_not_found"),
        Ok(Lookup::MissingBuild) => error(Status::NOT_FOUND, "build_not_found"),
        Err(_) => error(Status::SERVICE_UNAVAILABLE, "store_unavailable"),
    }
}

impl WorkSlices {
    pub(crate) fn new(builds: &builds::Builds) -> Self {
        Self {
            store: Store(builds.data.clone()),
            ports: builds.ports.clone(),
            warm_indexes: builds.warm_indexes.clone(),
        }
    }

    pub(crate) async fn run_pending(self, stop: git::Stop) -> Result<(), String> {
        let scheduler = Scheduler {
            store: self.store,
            ports: self.ports,
            warm_indexes: self.warm_indexes,
        };
        scheduler.pump(&stop).await;
        Ok(())
    }
}
