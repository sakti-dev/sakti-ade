use super::{Builds, DB, Error, INVALID, Res, id};
use axum::{
    Json, Router,
    body::to_bytes,
    extract::{Path, Request, State, rejection::PathRejection},
    http::{StatusCode as Status, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Serialize, de::DeserializeOwned};

pub(crate) fn router(service: Builds) -> Router {
    Router::new()
        .route(
            "/v1/missions/{id}/specification/changes",
            get(changes).fallback(method),
        )
        .route(
            "/v1/missions/{id}/build-preview",
            get(preview).fallback(method),
        )
        .route(
            "/v1/missions/{id}/build",
            get(current).post(approve).fallback(method),
        )
        .route(
            "/v1/missions/{id}/build/retry",
            post(retry).fallback(method),
        )
        .with_state(service)
}
fn json(status: Status, v: impl Serialize) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(v)).into_response()
}
async fn method() -> Response {
    json(
        Status::METHOD_NOT_ALLOWED,
        serde_json::json!({ "code": "invalid_request" }),
    )
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let code = match self {
            Self::Bases(p) => return json(Status::CONFLICT, p),
            Self::Spec(p) => return json(Status::CONFLICT, p),
            Self::Code(c) => c,
        };
        let status = match code {
            "invalid_request" => Status::BAD_REQUEST,
            "request_too_large" => Status::PAYLOAD_TOO_LARGE,
            "mission_not_found" | "build_not_found" => Status::NOT_FOUND,
            "request_id_conflict"
            | "build_in_progress"
            | "build_approval_conflict"
            | "worktree_conflict"
            | "orchestration_selection_required"
            | "orchestration_selection_stale"
            | "orchestration_not_installed"
            | "revision_exhausted" => Status::CONFLICT,
            "specification_not_approved"
            | "base_unavailable"
            | "project_unavailable"
            | "contract_freeze_check_required"
            | "contract_freeze_check_unavailable"
            | "contract_freeze_check_snapshot_missing"
            | "contract_freeze_check_snapshot_stale"
            | "contract_freeze_single_project_required"
            | "sequential_requires_single_project" => Status::UNPROCESSABLE_ENTITY,
            _ => Status::SERVICE_UNAVAILABLE,
        };
        json(status, serde_json::json!({ "code": code }))
    }
}
type Key = Result<Path<String>, PathRejection>;
fn mid(k: Key) -> Res<String> {
    id(&k.map_err(|_| INVALID)?.0)
}
async fn body<T: DeserializeOwned + Serialize>(req: Request) -> Res<T> {
    let (parts, b) = req.into_parts();
    const MAX: usize = 64 * 1024;
    if parts
        .headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
        .is_some_and(|n| n > MAX as u64)
    {
        return Err(Error::Code("request_too_large"));
    }
    if !parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok()?.split(';').next())
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("application/json"))
    {
        return Err(INVALID);
    }
    let bytes = to_bytes(b, MAX).await.map_err(|e| {
        if std::error::Error::source(&e).is_some_and(|c| c.is::<http_body_util::LengthLimitError>())
        {
            Error::Code("request_too_large")
        } else {
            INVALID
        }
    })?;
    let op: T = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
    if serde_json::to_value(&op).map_err(|_| INVALID)?
        != serde_json::from_slice::<serde_json::Value>(&bytes).map_err(|_| INVALID)?
    {
        return Err(INVALID);
    }
    Ok(op)
}
async fn preview(State(s): State<Builds>, k: Key) -> Res<Response> {
    let mid = mid(k)?;
    let _guard = s.merge_lock(&mid).lock_owned().await;
    let (preview, locations) = s.preview(&mid).await?;
    let revision = preview.specification.revision;
    let mission = (s.ports.mission)(mid).await.map_err(Error::callback)?;
    let (_keep, stop) = tokio::sync::watch::channel(false);
    s.reviewed_check_digest(&mission, &preview, &locations, &stop)
        .await?;
    let mut value = serde_json::to_value(preview).map_err(|_| DB)?;
    let (pins, _) = s
        .reviewed_changes(&mission, Some(revision), &stop)
        .await
        .map_err(|_| Error::Code("worktree_conflict"))?;
    if !pins.is_empty() {
        value["specify_commits"] = serde_json::json!(pins)
    }
    Ok(json(Status::OK, value))
}
async fn changes(State(s): State<Builds>, k: Key) -> Res<Response> {
    let mid = mid(k)?;
    let _guard = s.merge_lock(&mid).lock_owned().await;
    if s.current(mid.clone()).await.map_err(|_| DB)?.is_some() {
        return Err(Error::Code("build_in_progress"));
    }
    let mission = (s.ports.mission)(mid).await.map_err(Error::callback)?;
    let (_keep, stop) = tokio::sync::watch::channel(false);
    let (pins, changes) = s
        .reviewed_changes(&mission, None, &stop)
        .await
        .map_err(|_| Error::Code("worktree_conflict"))?;
    Ok(json(
        Status::OK,
        serde_json::json!({"changes":changes,"specify_commits":pins}),
    ))
}
async fn current(State(s): State<Builds>, k: Key) -> Res<Response> {
    let m = mid(k)?;
    (s.ports.mission)(m.clone())
        .await
        .map_err(Error::callback)?;
    Ok(json(
        Status::OK,
        s.current(m)
            .await
            .map_err(|_| DB)?
            .ok_or(Error::Code("build_not_found"))?,
    ))
}
async fn approve(State(s): State<Builds>, k: Key, r: Request) -> Res<Response> {
    let (new, b) = s.approve(mid(k)?, body(r).await?).await?;
    tracing::info!(event = "build_approval_resolved", mission_id = %b.mission_id,
        build_id = %b.build_id, replayed = !new);
    Ok(json(if new { Status::ACCEPTED } else { Status::OK }, b))
}
async fn retry(State(s): State<Builds>, k: Key, r: Request) -> Res<Response> {
    let (new, b) = s.retry(mid(k)?, body(r).await?).await?;
    tracing::info!(event = "build_retry_resolved", mission_id = %b.mission_id,
        build_id = %b.build_id, replayed = !new);
    Ok(json(if new { Status::ACCEPTED } else { Status::OK }, b))
}
