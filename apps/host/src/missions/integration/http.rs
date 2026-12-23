use super::{Error, Res, Service, git, store, valid};
use crate::lifecycle_contract::RequestId;
use axum::{
    Json, Router,
    body::Bytes,
    extract::{
        DefaultBodyLimit, Path, State,
        rejection::{BytesRejection, PathRejection},
    },
    http::{
        HeaderMap, StatusCode as Status,
        header::{CACHE_CONTROL, CONTENT_TYPE},
    },
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::json;

fn reply(status: Status, value: impl serde::Serialize) -> Response {
    (status, [(CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

impl Error {
    pub(super) fn code(&self) -> &'static str {
        match self {
            Self::Invalid => "invalid_request",
            Self::MissingMission => "mission_not_found",
            Self::MissingAttempt => "attempt_not_found",
            Self::Conflict => "idempotency_conflict",
            Self::Stale => "stale_state",
            Self::Storage => "store_unavailable",
        }
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let status = match self {
            Self::Invalid => Status::BAD_REQUEST,
            Self::MissingMission | Self::MissingAttempt => Status::NOT_FOUND,
            Self::Stale | Self::Conflict => Status::CONFLICT,
            Self::Storage => Status::SERVICE_UNAVAILABLE,
        };
        reply(status, json!({ "code": self.code() }))
    }
}

pub(crate) fn router(service: Service) -> Router {
    Router::new()
        .route(
            "/v1/missions/{id}/worker-integrations",
            get(snapshot).head(method).fallback(method),
        )
        .route(
            "/v1/missions/{id}/worker-integrations/{attempt_id}/retry",
            post(retry).fallback(method),
        )
        .layer(DefaultBodyLimit::max(32 * 1024))
        .with_state(service)
}

async fn method() -> Response {
    reply(
        Status::METHOD_NOT_ALLOWED,
        json!({ "code": "invalid_request"}),
    )
}

async fn snapshot(
    State(s): State<Service>,
    path: Result<Path<String>, PathRejection>,
) -> Res<Response> {
    let Path(m) = path.map_err(|_| Error::Invalid)?;
    if !valid(&m) {
        return Err(Error::Invalid);
    }
    let integrations = store::snapshot(&s.root.join("host.sqlite3"), &m).await?;
    Ok(reply(Status::OK, json!({ "integrations": integrations })))
}

async fn retry(
    State(s): State<Service>,
    path: Result<Path<(String, String)>, PathRejection>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Res<Response> {
    let Path((m, a)) = path.map_err(|_| Error::Invalid)?;
    let bytes = body.map_err(|_| Error::Invalid)?;
    // Struct deserializers also accept a positional array. The wire contract
    // accepts only the object form and rejects duplicate or unknown fields.
    let json = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(';').next())
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("application/json"));
    if !json || bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return Err(Error::Invalid);
    }
    let request: RequestId = serde_json::from_slice(&bytes).map_err(|_| Error::Invalid)?;
    if !valid(&m) || !valid(&a) || !valid(&request.request_id) {
        return Err(Error::Invalid);
    }
    let key = request.request_id.clone();
    let Some(check) = s
        .read(async |db| store::retry(db, &m, &a, &key).await)
        .await?
    else {
        return Ok(reply(Status::OK, request));
    };
    // Disconnecting HTTP clients must not strand a Git process or release its
    // semaphore slot before the bounded probe has reaped the process group.
    let permit = s
        .probes
        .clone()
        .try_acquire_owned()
        .map_err(|_| Error::Storage)?;
    let root = s.root.clone();
    let stop = s.probe_stop.subscribe();
    let (check, tip) = tokio::spawn(async move {
        let _permit = permit;
        let tip = git::retry_tip(&root, &check, &stop)
            .await
            .map_err(|_| Error::Stale)?;
        Ok::<_, Error>((check, tip))
    })
    .await
    .map_err(|_| Error::Storage)??;
    let key = request.request_id.clone();
    let fresh = s
        .write(move |db| Box::pin(async move { store::accept(db, &check, &key, &tip).await }))
        .await?;
    Ok(reply(
        if fresh { Status::ACCEPTED } else { Status::OK },
        request,
    ))
}
