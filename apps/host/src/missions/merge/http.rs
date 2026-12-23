use axum::{
    Json, Router,
    body::to_bytes,
    extract::{Path, Request, State, rejection::PathRejection},
    http::{StatusCode as Status, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::{Error, INVALID, Res, Service, id, store};
use crate::lifecycle_contract::{MergeRequest, RequestId};

pub(crate) fn router(service: Service) -> Router {
    Router::new()
        .route(
            "/v1/missions/{id}/merge",
            get(current).post(approve).fallback(method),
        )
        .route(
            "/v1/missions/{id}/merge/repair",
            post(repair).fallback(method),
        )
        .with_state(service)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Repair {
    request_id: String,
    review_id: String,
    project_id: String,
}

fn json(status: Status, body: impl Serialize) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

async fn method() -> Response {
    json(
        Status::METHOD_NOT_ALLOWED,
        serde_json::json!({"code":"invalid_request"}),
    )
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let status = match self.0 {
            "invalid_request" => Status::BAD_REQUEST,
            "mission_not_found" | "review_not_found" | "project_not_found" => Status::NOT_FOUND,
            "idempotency_conflict" | "stale_state" => Status::CONFLICT,
            _ => Status::SERVICE_UNAVAILABLE,
        };
        json(status, serde_json::json!({"code":self.0}))
    }
}

type Key = Result<Path<String>, PathRejection>;

async fn body<T: DeserializeOwned>(r: Request) -> Res<T> {
    if !r
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|h| h.to_str().ok()?.split(';').next())
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("application/json"))
    {
        return Err(INVALID);
    }
    let bytes = to_bytes(r.into_body(), 32 * 1024)
        .await
        .map_err(|_| INVALID)?;
    serde_json::from_slice(&bytes).map_err(|_| INVALID)
}

async fn current(State(s): State<Service>, k: Key) -> Res<Response> {
    let mid = id(&k.map_err(|_| INVALID)?.0)?;
    Ok(json(Status::OK, store::snapshot(&s.root, &mid).await?))
}

async fn approve(State(s): State<Service>, k: Key, r: Request) -> Res<Response> {
    let op: MergeRequest = body(r).await?;
    submit(s, k, op, None).await
}

async fn repair(State(s): State<Service>, k: Key, r: Request) -> Res<Response> {
    let op: Repair = body(r).await?;
    let merge = MergeRequest {
        request_id: op.request_id,
        review_id: op.review_id,
    };
    submit(s, k, merge, Some(id(&op.project_id)?)).await
}

async fn submit(s: Service, k: Key, op: MergeRequest, project: Option<String>) -> Res<Response> {
    let mid = id(&k.map_err(|_| INVALID)?.0)?;
    let request = id(&op.request_id)?;
    let review = id(&op.review_id)?;
    let ack = RequestId {
        request_id: request.clone(),
    };
    let wake = s.wake.clone();
    let mission = mid.clone();
    let new = tokio::spawn(async move {
        let new = s
            .write(move |db| {
                Box::pin(async move {
                    store::authorize(db, &mid, &request, &review, project.as_deref()).await
                })
            })
            .await?;
        // Wake after commit, even when the HTTP waiter disconnects.
        if new {
            wake.notify_one();
        }
        Ok::<_, Error>(new)
    })
    .await
    .map_err(|_| super::DB)??;
    tracing::info!(event = "merge_approval_resolved", mission_id = %mission,
        operation_id = %ack.request_id, replayed = !new);
    Ok(json(if new { Status::ACCEPTED } else { Status::OK }, ack))
}
