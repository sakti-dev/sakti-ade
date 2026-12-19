use super::{Harnesses, registry};
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use sakti_protocol::InstallAgentRequest;
use serde::Serialize;
use serde_json::{Value, json};

const LIMIT: usize = 8192;
fn reply(status: StatusCode, body: impl Serialize) -> Response {
    (
        status,
        [(header::CACHE_CONTROL, "no-store")],
        axum::Json(body),
    )
        .into_response()
}
fn error(code: &str) -> Response {
    let status = match code {
        "invalid_request" => StatusCode::BAD_REQUEST,
        "unknown_agent" => StatusCode::NOT_FOUND,
        "registry_version_conflict" | "request_id_conflict" | "installation_in_progress" => {
            StatusCode::CONFLICT
        }
        "request_too_large" => StatusCode::PAYLOAD_TOO_LARGE,
        "unsupported_platform" | "invalid_configuration" => StatusCode::UNPROCESSABLE_ENTITY,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    };
    reply(status, json!({"code":code}))
}
pub(crate) fn router(h: Harnesses) -> Router {
    let artifacts = super::toolkits::codemode::artifacts_http::router(h.root());
    Router::new()
        .route("/v1/agents/{id}/installation", get(status).post(install))
        .route("/v1/agents/{id}/probe", axum::routing::post(probe))
        .with_state(h)
        .merge(artifacts)
}
async fn status(State(h): State<Harnesses>, Path(id): Path<String>) -> Response {
    let Some(r) = registry::get(&id) else {
        return error("unknown_agent");
    };
    match h.status(r).await {
        Ok(s) => reply(StatusCode::OK, s),
        Err(c) => error(&c),
    }
}
async fn install(
    State(h): State<Harnesses>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let Some(r) = registry::get(&id) else {
        return error("unknown_agent");
    };
    let Ok(bytes) = to_bytes(body, LIMIT).await else {
        return error("request_too_large");
    };
    if !headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|s| {
            s.split(';')
                .next()
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("application/json"))
        })
    {
        return error("invalid_request");
    }
    let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
        return error("invalid_request");
    };
    if !v.as_object().is_some_and(|o| o.len() == 2) {
        return error("invalid_request");
    }
    // Deserialize from original bytes too, so serde rejects duplicate fields.
    let Ok(req) = serde_json::from_slice::<InstallAgentRequest>(&bytes) else {
        return error("invalid_request");
    };
    if req.expected_version.trim().is_empty() || req.expected_version.len() > 64 {
        return error("invalid_request");
    }
    match h.install(r, req).await {
        Ok((true, s)) => reply(StatusCode::ACCEPTED, s),
        Ok((false, s)) => reply(StatusCode::OK, s),
        Err(c) => error(&c),
    }
}
async fn probe(State(h): State<Harnesses>, Path(id): Path<String>, body: Body) -> Response {
    let Some(r) = registry::get(&id) else {
        return error("unknown_agent");
    };
    match to_bytes(body, LIMIT).await {
        Ok(b) if b.is_empty() => {}
        Ok(_) => return error("invalid_request"),
        Err(_) => return error("request_too_large"),
    }
    match h.probe(r).await {
        Ok(p) => reply(StatusCode::OK, p),
        Err(c) => error(&c),
    }
}
