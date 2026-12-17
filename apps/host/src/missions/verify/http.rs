use axum::{
    Json, Router,
    body::Bytes,
    extract::{
        DefaultBodyLimit, Path, Query, RawQuery, State,
        rejection::{BytesRejection, PathRejection, QueryRejection},
    },
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Action, Fault, INVALID, RequestId, Res, Service, chat, id, store};

pub(crate) fn router(service: Service) -> Router {
    Router::new()
        .route(
            "/v1/missions/{id}/verify",
            get(view).head(method).fallback(method),
        )
        .route(
            "/v1/missions/{id}/verify/retry",
            post(retry).fallback(method),
        )
        .route(
            "/v1/missions/{id}/verify/rework",
            post(rework).fallback(method),
        )
        .layer(DefaultBodyLimit::max(32 * 1024))
        .route(
            "/v1/missions/{id}/verify/reviews/{review_id}/runs/{run_id}/chat",
            get(transcript).head(method).fallback(method),
        )
        .route(
            "/v1/missions/{id}/verify/reviews/{review_id}/runs/{run_id}/chat/messages",
            post(send_message)
                .fallback(method)
                .layer(DefaultBodyLimit::max(64 * 1024)),
        )
        .with_state(service)
}

fn response(status: StatusCode, data: Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(data)).into_response()
}

impl IntoResponse for Fault {
    fn into_response(self) -> Response {
        let status = match self.0 {
            "invalid_request" => StatusCode::BAD_REQUEST,
            "mission_not_found" | "review_not_found" => StatusCode::NOT_FOUND,
            "stale_state" | "idempotency_conflict" => StatusCode::CONFLICT,
            "request_too_large" => StatusCode::PAYLOAD_TOO_LARGE,
            _ => StatusCode::SERVICE_UNAVAILABLE,
        };
        response(status, json!({"code":self.0}))
    }
}

async fn method() -> Response {
    response(
        StatusCode::METHOD_NOT_ALLOWED,
        json!({"code":"invalid_request"}),
    )
}

type Route = Result<Path<String>, PathRejection>;

fn mission(route: Route) -> Res<String> {
    let Path(m) = route.map_err(|_| INVALID)?;
    id(&m).then_some(m).ok_or(INVALID)
}

async fn view(State(s): State<Service>, path: Route) -> Res<Response> {
    let m = mission(path)?;
    let data = s.db(false, move |db| store::view(db, &m)).await?;
    Ok(response(StatusCode::OK, data))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Retry {
    request_id: String,
    review_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rework {
    request_id: String,
    review_id: String,
    direction: String,
}

type Input = Result<Bytes, BytesRejection>;

fn body<T: serde::de::DeserializeOwned>(headers: &HeaderMap, input: Input) -> Res<T> {
    if !headers
        .get(header::CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json"))
    {
        return Err(INVALID);
    }
    let bytes = input.map_err(|e| {
        if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
            Fault("request_too_large")
        } else {
            INVALID
        }
    })?;
    // Decode the original bytes so duplicate fields cannot be collapsed by Value.
    if bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return Err(INVALID);
    }
    serde_json::from_slice(&bytes).map_err(|_| INVALID)
}

async fn retry(
    State(s): State<Service>,
    path: Route,
    headers: HeaderMap,
    input: Input,
) -> Res<Response> {
    let Retry {
        request_id,
        review_id,
    } = body(&headers, input)?;
    ack(s, mission(path)?, request_id, Action::Retry { review_id }).await
}

async fn rework(
    State(s): State<Service>,
    path: Route,
    headers: HeaderMap,
    input: Input,
) -> Res<Response> {
    let Rework {
        request_id,
        review_id,
        direction,
    } = body(&headers, input)?;
    if direction.trim().is_empty() || direction.len() > 8192 {
        return Err(INVALID);
    }
    ack(
        s,
        mission(path)?,
        request_id,
        Action::Rework {
            review_id,
            direction,
        },
    )
    .await
}

async fn ack(s: Service, mission: String, request_id: String, action: Action) -> Res<Response> {
    let req = RequestId { request_id };
    let fresh = s.command(mission.clone(), req.clone(), action).await?;
    tracing::info!(event = "verify_command_resolved", mission_id = %mission,
        request_id = %req.request_id, replayed = !fresh);
    let status = if fresh {
        StatusCode::ACCEPTED
    } else {
        StatusCode::OK
    };
    Ok(response(status, json!(req)))
}

type ChatRoute = Result<Path<chat::Target>, PathRejection>;

async fn transcript(
    State(s): State<Service>,
    path: ChatRoute,
    query: Result<Query<chat::Page>, QueryRejection>,
) -> Res<Response> {
    let Path(target) = path.map_err(|_| INVALID)?;
    let Query(page) = query.map_err(|_| INVALID)?;
    let data = s.transcript(target, page).await?;
    Ok(response(StatusCode::OK, json!(data)))
}

async fn send_message(
    State(s): State<Service>,
    path: ChatRoute,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
    input: Input,
) -> Res<Response> {
    let Path(target) = path.map_err(|_| INVALID)?;
    if query.is_some() {
        return Err(INVALID);
    }
    let (fresh, message) = s.send_message(target, body(&headers, input)?).await?;
    let status = if fresh {
        StatusCode::ACCEPTED
    } else {
        StatusCode::OK
    };
    Ok(response(status, json!(message)))
}
