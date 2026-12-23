//! Read-only Mission diffs. Only incident bookkeeping may write, never Git.
//! The Host owns the data-directory lock, migrations and wake delivery.
mod mission;
mod onboarding;
mod project;
#[rustfmt::skip]
#[allow(dead_code, reason = "Reylo generates additional query methods")]
#[allow(clippy::clone_on_copy, reason = "Reylo 0.13 clones borrowed query parameters")]
mod queries;
mod store;
pub(crate) mod wire;

use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    extract::{
        Path as Route, Query, State,
        rejection::{PathRejection, QueryRejection},
    },
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use sakti_mission_diff::{
    DiffError, Limits, MissionDiff, WorktreeFiles, WorktreeIdentity, read_diff, read_worktree_files,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::Semaphore;
use uuid::Uuid;

const LIMITS: Limits = Limits {
    max_entries: 512,
    max_patch_bytes_per_file: 32 * 1024,
    max_total_patch_bytes: 256 * 1024,
    timeout: Duration::from_secs(10),
};
const READERS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DiffServiceError {
    InvalidRequest,
    MissionNotFound,
    BuildNotFound,
    ProjectNotFound,
    ProjectNotInMission,
    WorktreeNotReady,
    ChangedDuringRead,
    WorktreeUnavailable,
    BaseUnavailable,
    DiffTimeout,
    DiffFailed,
    StoreUnavailable,
}

use DiffServiceError as Error;
type Result<T> = std::result::Result<T, Error>;
type ReadResult = std::result::Result<MissionDiff, DiffError>;
type Reader = dyn Fn(&WorktreeIdentity, Limits) -> ReadResult + Send + Sync;

impl From<DiffError> for Error {
    fn from(error: DiffError) -> Self {
        match error {
            DiffError::ChangedDuringRead => Self::ChangedDuringRead,
            DiffError::WorktreeUnavailable => Self::WorktreeUnavailable,
            DiffError::BaseUnavailable => Self::BaseUnavailable,
            DiffError::TimedOut => Self::DiffTimeout,
            DiffError::GitFailed | DiffError::InvalidInput => Self::DiffFailed,
        }
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let status = match self {
            Self::InvalidRequest => StatusCode::BAD_REQUEST,
            Self::MissionNotFound
            | Self::BuildNotFound
            | Self::ProjectNotFound
            | Self::ProjectNotInMission => StatusCode::NOT_FOUND,
            Self::WorktreeNotReady | Self::ChangedDuringRead => StatusCode::CONFLICT,
            _ => StatusCode::SERVICE_UNAVAILABLE,
        };
        response(status, json!({"code":self}))
    }
}

fn response(status: StatusCode, body: serde_json::Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

#[allow(
    dead_code,
    reason = "Reserved for the future Leader notification consumer"
)]
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PendingWake {
    pub(crate) incident_id: String,
    pub(crate) mission_id: String,
    pub(crate) project_id: String,
}

/// Non-consuming, including previously resolved incidents awaiting delivery.
#[allow(
    dead_code,
    reason = "Reserved for the future Leader notification consumer"
)]
pub(crate) async fn pending_wakes(data_dir: &Path) -> Result<Vec<PendingWake>> {
    store::pending(data_dir).await
}

struct Service {
    data: PathBuf,
    permits: Arc<Semaphore>,
    reader: Arc<Reader>,
}

pub(crate) fn router(data_dir: PathBuf) -> Router {
    with_reader(data_dir, read_diff)
}

// A test can synchronize at the real reader boundary without global hooks.
pub(super) fn with_reader(
    data: PathBuf,
    reader: impl Fn(&WorktreeIdentity, Limits) -> ReadResult + Send + Sync + 'static,
) -> Router {
    Router::new()
        .route(
            "/v1/missions/{id}/git",
            get(mission::snapshot).head(method).fallback(method),
        )
        .route(
            "/v1/missions/{id}/projects/{project_id}/diff",
            get(snapshot).head(method).fallback(method),
        )
        .route(
            "/v1/missions/{id}/projects/{project_id}/files",
            get(files).head(method).fallback(method),
        )
        .route("/v1/projects/{id}/files", get(project::files))
        .route("/v1/projects/{id}/git", get(project::git))
        .with_state(Arc::new(Service {
            data,
            permits: Arc::new(Semaphore::new(READERS)),
            reader: Arc::new(reader),
        }))
}

async fn method() -> Response {
    response(
        StatusCode::METHOD_NOT_ALLOWED,
        json!({"code":"invalid_request"}),
    )
}

struct Key {
    mission: String,
    project: String,
}

fn id(input: &str) -> Result<String> {
    let uuid = Uuid::try_parse(input).map_err(|_| Error::InvalidRequest)?;
    if input.len() != 36
        || uuid.get_version_num() != 4
        || uuid.get_variant() != uuid::Variant::RFC4122
    {
        return Err(Error::InvalidRequest);
    }
    Ok(uuid.to_string())
}

async fn snapshot(
    State(service): State<Arc<Service>>,
    path: std::result::Result<Route<(String, String)>, PathRejection>,
) -> Result<Response> {
    let Route((mission, project)) = path.map_err(|_| Error::InvalidRequest)?;
    let key = Key {
        mission: id(&mission)?,
        project: id(&project)?,
    };
    let deadline = Instant::now() + LIMITS.timeout;
    let permit = tokio::time::timeout(LIMITS.timeout, service.permits.clone().acquire_owned())
        .await
        .map_err(|_| Error::DiffTimeout)?
        .map_err(|_| Error::DiffFailed)?;
    tokio::spawn(async move {
        // The request can disconnect while a Git read still owns the permit.
        let _permit = permit;
        let diff = service.read(&key, deadline).await?;
        Ok(response(StatusCode::OK, wire::snapshot(diff)))
    })
    .await
    .map_err(|_| Error::DiffFailed)?
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileQuery {
    path: Option<String>,
}

async fn files(
    State(service): State<Arc<Service>>,
    path: std::result::Result<Route<(String, String)>, PathRejection>,
    query: std::result::Result<Query<FileQuery>, QueryRejection>,
) -> Result<Response> {
    let Route((mission, project)) = path.map_err(|_| Error::InvalidRequest)?;
    let Query(query) = query.map_err(|_| Error::InvalidRequest)?;
    let key = Key {
        mission: id(&mission)?,
        project: id(&project)?,
    };
    let deadline = Instant::now() + LIMITS.timeout;
    let permit = tokio::time::timeout(LIMITS.timeout, service.permits.clone().acquire_owned())
        .await
        .map_err(|_| Error::DiffTimeout)?
        .map_err(|_| Error::DiffFailed)?;
    tokio::spawn(async move {
        let _permit = permit;
        let mut db = store::connect(&service.data).await?;
        if let Some(before) = onboarding::worktree(&mut db, &service.data, &key).await? {
            let identity = before.identity.clone();
            let result = tokio::task::spawn_blocking(move || {
                read_worktree_files(&identity, query.path.as_deref(), deadline)
            })
            .await
            .map_err(|_| Error::DiffFailed)?;
            before.recheck(&mut db, &service.data, &key).await?;
            return file_response(result);
        }
        let before = store::observe_member(&mut db, &key, false).await?;
        let (identity, common_id) = service.identity(&key, &before.record)?;
        if !same_common(&identity, common_id) {
            return Err(Error::WorktreeUnavailable);
        }
        let (identity, result) = tokio::task::spawn_blocking(move || {
            let result = read_worktree_files(&identity, query.path.as_deref(), deadline);
            (identity, result)
        })
        .await
        .map_err(|_| Error::DiffFailed)?;
        let after = store::observe_member(&mut db, &key, false).await;
        match after {
            Ok(now) if now.record == before.record && same_common(&identity, common_id) => (),
            Err(Error::StoreUnavailable) => return Err(Error::StoreUnavailable),
            _ => return Err(Error::ChangedDuringRead),
        }
        file_response(result)
    })
    .await
    .map_err(|_| Error::DiffFailed)?
}

fn file_response(result: std::result::Result<WorktreeFiles, DiffError>) -> Result<Response> {
    Ok(
        match result.map_err(|error| match error {
            DiffError::InvalidInput => Error::InvalidRequest,
            other => other.into(),
        })? {
            WorktreeFiles::List { paths, incomplete } => response(
                StatusCode::OK,
                json!({"paths": paths, "incomplete": incomplete}),
            ),
            WorktreeFiles::Text(source) => response(StatusCode::OK, json!({"source": source})),
            WorktreeFiles::Unreadable => response(
                StatusCode::UNPROCESSABLE_ENTITY,
                json!({"code": "file_unreadable"}),
            ),
        },
    )
}

// Private JSON written by builds::git::Location. The original checkout is
// not the Mission tree. Use the worktree path and directory_id on the member.
#[derive(Deserialize)]
struct Location {
    common: PathBuf,
    common_id: String,
}

fn stamp(value: &str) -> Result<(u64, u64)> {
    let (dev, ino) = value.split_once(':').ok_or(Error::StoreUnavailable)?;
    Ok((
        dev.parse().map_err(|_| Error::StoreUnavailable)?,
        ino.parse().map_err(|_| Error::StoreUnavailable)?,
    ))
}

fn same_common(identity: &WorktreeIdentity, common_id: (u64, u64)) -> bool {
    identity
        .canonical_common_dir
        .symlink_metadata()
        .is_ok_and(|m| m.is_dir() && (m.dev(), m.ino()) == common_id)
}

impl Service {
    fn identity(
        &self,
        key: &Key,
        record: &store::Record,
    ) -> Result<(WorktreeIdentity, (u64, u64))> {
        let location: Location =
            serde_json::from_str(&record.location).map_err(|_| Error::StoreUnavailable)?;
        let expected = self
            .data
            .join("missions")
            .join(&key.mission)
            .join("worktrees")
            .join(&key.project);
        if expected.as_os_str() != Path::new(&record.path).as_os_str()
            || !location.common.is_absolute()
            || record.branch.is_empty()
        {
            return Err(Error::StoreUnavailable);
        }
        let (device, inode) = stamp(&record.directory)?;
        let common_id = stamp(&location.common_id)?;
        let identity = WorktreeIdentity {
            canonical_root: record.path.clone().into(),
            canonical_common_dir: location.common,
            device,
            inode,
            expected_ref: format!("refs/heads/{}", record.branch),
            build_base_commit: record.base.clone(),
        };
        Ok((identity, common_id))
    }

    async fn read(&self, key: &Key, deadline: Instant) -> Result<MissionDiff> {
        let mut db = store::connect(&self.data).await?;
        let before = store::observe(&mut db, key).await?;
        let (identity, common_id) = self.identity(key, &before.record)?;
        let read = || {
            let identity = identity.clone();
            let reader = self.reader.clone();
            tokio::task::spawn_blocking(move || {
                let verified = same_common(&identity, common_id);
                let timeout = deadline.saturating_duration_since(Instant::now());
                if timeout.is_zero() {
                    return Err(DiffError::TimedOut);
                }
                if !verified {
                    return Err(DiffError::WorktreeUnavailable);
                }
                let outcome = reader(&identity, Limits { timeout, ..LIMITS });
                if Instant::now() >= deadline {
                    return Err(DiffError::TimedOut);
                }
                if !same_common(&identity, common_id) {
                    return Err(DiffError::ChangedDuringRead);
                }
                outcome
            })
        };

        let mut result = read().await.map_err(|_| Error::DiffFailed)?;
        if let Err(first @ (DiffError::WorktreeUnavailable | DiffError::BaseUnavailable)) = result {
            store::recheck(&mut db, key, &before).await?;
            // Confirm the same failure independently, sharing one deadline.
            // A successful second probe is conflicting evidence, not recovery.
            result = match read().await.map_err(|_| Error::DiffFailed)? {
                Err(second) if second == first => Err(first),
                Ok(_) | Err(DiffError::WorktreeUnavailable | DiffError::BaseUnavailable) => {
                    Err(DiffError::ChangedDuringRead)
                }
                Err(other) => Err(other),
            };
        }
        store::finish(&mut db, key, &before, result.as_ref().err().copied()).await?;
        result.map_err(Error::from)
    }
}
