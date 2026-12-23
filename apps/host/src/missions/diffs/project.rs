use super::{
    Arc, Error, FileQuery, Instant, LIMITS, Query, QueryRejection, Response, Result, Route,
    Service, State, StatusCode, file_response, id, read_worktree_files, response, store, wire,
};
use crate::projects::repository;
use sakti_mission_diff::WorktreeIdentity;

async fn read(
    service: Arc<Service>,
    project: String,
    read: impl FnOnce(&Service, &WorktreeIdentity, Instant) -> Result<Response> + Send + 'static,
) -> Result<Response> {
    let project = id(&project)?;
    let deadline = Instant::now() + LIMITS.timeout;
    let permit = tokio::time::timeout(LIMITS.timeout, service.permits.clone().acquire_owned())
        .await
        .map_err(|_| Error::DiffTimeout)?
        .map_err(|_| Error::DiffFailed)?;
    tokio::spawn(async move {
        let _permit = permit;
        let mut db = store::connect(&service.data).await?;
        let (_, identity) = repository::registered_async(&mut db, &project, deadline)
            .await
            .map_err(|error| match error {
                repository::Error::Unknown => Error::ProjectNotFound,
                repository::Error::Unavailable => Error::WorktreeUnavailable,
            })?;
        tokio::task::spawn_blocking(move || read(&service, &identity, deadline))
            .await
            .map_err(|_| Error::DiffFailed)?
    })
    .await
    .map_err(|_| Error::DiffFailed)?
}

pub(super) async fn files(
    State(service): State<Arc<Service>>,
    Route(project): Route<String>,
    query: std::result::Result<Query<FileQuery>, QueryRejection>,
) -> Result<Response> {
    let Query(query) = query.map_err(|_| Error::InvalidRequest)?;
    read(service, project, move |_, identity, deadline| {
        file_response(read_worktree_files(
            identity,
            query.path.as_deref(),
            deadline,
        ))
    })
    .await
}

pub(super) async fn git(
    State(service): State<Arc<Service>>,
    Route(project): Route<String>,
) -> Result<Response> {
    read(service, project, |service, identity, deadline| {
        let diff = (service.reader)(
            identity,
            sakti_mission_diff::Limits {
                timeout: deadline.saturating_duration_since(Instant::now()),
                ..LIMITS
            },
        )?;
        if diff.base_commit != diff.head_commit {
            return Err(Error::ChangedDuringRead);
        }
        Ok(response(StatusCode::OK, wire::snapshot(diff)))
    })
    .await
}
