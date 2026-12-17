use super::{
    Error, MAX_SAFE, Result, canonical, store, valid_text,
    wire::{FinishChat, Page, SendMessage},
};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{
        DefaultBodyLimit, Path, RawQuery, State,
        rejection::{BytesRejection, PathRejection},
    },
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::json;
use std::path::PathBuf;

type Route = std::result::Result<Path<(String, String)>, PathRejection>;
type Body = std::result::Result<Bytes, BytesRejection>;

pub(crate) fn router(data_root: PathBuf) -> Router {
    Router::new()
        .route(
            "/v1/missions/{id}/work-slices/{slice}/chat",
            get(chat).head(method).fallback(method),
        )
        .route(
            "/v1/missions/{id}/work-slices/{slice}/chat/handoff",
            get(handoff).head(method).fallback(method),
        )
        .route(
            "/v1/missions/{id}/work-slices/{slice}/chat/messages",
            post(messages).fallback(method),
        )
        .route(
            "/v1/missions/{id}/work-slices/{slice}/chat/finish",
            post(finish).fallback(method),
        )
        .layer(DefaultBodyLimit::max(16 * 1024))
        .with_state(data_root)
}

fn response(status: StatusCode, body: impl Serialize) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

async fn method() -> Response {
    response(
        StatusCode::METHOD_NOT_ALLOWED,
        json!({"code":"method_not_allowed"}),
    )
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, code) = match self {
            Self::Invalid => (StatusCode::BAD_REQUEST, "invalid_request"),
            Self::MissingMission => (StatusCode::NOT_FOUND, "mission_not_found"),
            Self::MissingSlice => (StatusCode::NOT_FOUND, "work_slice_not_found"),
            Self::MissingAttempt => (StatusCode::NOT_FOUND, "attempt_not_found"),
            Self::Stale => (StatusCode::CONFLICT, "stale_attempt"),
            Self::Closed => (StatusCode::CONFLICT, "chat_closed"),
            Self::Conflict => (StatusCode::CONFLICT, "idempotency_conflict"),
            Self::Full => (StatusCode::CONFLICT, "queue_full"),
            Self::UnsupportedModel => {
                (StatusCode::UNPROCESSABLE_ENTITY, "unsupported_worker_model")
            }
            Self::SwitchBlocked => (StatusCode::CONFLICT, "worker_switch_blocked"),
            Self::Store => (StatusCode::SERVICE_UNAVAILABLE, "store_unavailable"),
        };
        response(status, json!({"code":code}))
    }
}

fn path(route: Route) -> Result<(String, String)> {
    let Path((mid, sid)) = route.map_err(|_| Error::Invalid)?;
    if !canonical(&mid)
        || !(1..=64).contains(&sid.len())
        || !sid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(Error::Invalid);
    }
    Ok((mid, sid))
}

fn number(raw: &str) -> Result<u64> {
    if !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::Invalid);
    }
    raw.parse::<u64>()
        .ok()
        .filter(|n| *n <= MAX_SAFE)
        .ok_or(Error::Invalid)
}

fn page(query: Option<String>) -> Result<Page> {
    let (mut attempt_id, mut message, mut reply, mut limit) = (None, None, None, None);
    if let Some(raw) = query {
        for part in raw.split('&') {
            let (key, value) = part.split_once('=').ok_or(Error::Invalid)?;
            match key {
                "attempt_id" if attempt_id.is_none() && canonical(value) => {
                    attempt_id = Some(value.to_owned());
                }
                "after_message" if message.is_none() => message = Some(number(value)?),
                "after_reply" if reply.is_none() => reply = Some(number(value)?),
                "limit" if limit.is_none() => limit = Some(number(value)?),
                _ => return Err(Error::Invalid),
            }
        }
    }
    let limit = limit.unwrap_or(20);
    if !(1..=25).contains(&limit) {
        return Err(Error::Invalid);
    }
    Ok(Page {
        attempt_id,
        after_message: message.unwrap_or(0),
        after_reply: reply.unwrap_or(0),
        limit: limit as usize,
    })
}

fn parse<T: DeserializeOwned>(query: Option<String>, headers: HeaderMap, body: Body) -> Result<T> {
    let types = headers.get_all(header::CONTENT_TYPE);
    let mut types = types.iter();
    let mime = types
        .next()
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.split(';').next());
    let bytes = body.map_err(|_| Error::Invalid)?;
    if query.is_some()
        || types.next().is_some()
        || !mime.is_some_and(|s| s.trim().eq_ignore_ascii_case("application/json"))
        || bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{')
    {
        return Err(Error::Invalid);
    }
    serde_json::from_slice(&bytes).map_err(|_| Error::Invalid)
}

async fn chat(
    State(root): State<PathBuf>,
    route: Route,
    RawQuery(query): RawQuery,
) -> Result<Response> {
    let (mid, sid) = path(route)?;
    let page = page(query)?;
    let result = store::read(root, mid, sid, page).await?;
    Ok(response(StatusCode::OK, result))
}

async fn handoff(
    State(root): State<PathBuf>,
    route: Route,
    RawQuery(query): RawQuery,
) -> Result<Response> {
    let (mid, sid) = path(route)?;
    let attempt = query
        .as_deref()
        .and_then(|raw| raw.strip_prefix("attempt_id="))
        .filter(|id| canonical(id))
        .ok_or(Error::Invalid)?;
    let result = store::read_handoff(root, mid, sid, attempt.to_owned()).await?;
    Ok(response(StatusCode::OK, result))
}

fn receipt<T: Serialize>((created, row): (bool, T)) -> Response {
    let status = if created {
        StatusCode::ACCEPTED
    } else {
        StatusCode::OK
    };
    response(status, row)
}

async fn messages(
    State(root): State<PathBuf>,
    route: Route,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
    body: Body,
) -> Result<Response> {
    let (mid, sid) = path(route)?;
    let req: SendMessage = parse(query, headers, body)?;
    if !canonical(&req.attempt_id) || !canonical(&req.request_id) || !valid_text(&req.text) {
        return Err(Error::Invalid);
    }
    Ok(receipt(store::send(root, mid, sid, req).await?))
}

async fn finish(
    State(root): State<PathBuf>,
    route: Route,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
    body: Body,
) -> Result<Response> {
    let (mid, sid) = path(route)?;
    let req: FinishChat = parse(query, headers, body)?;
    if !canonical(&req.attempt_id) || !canonical(&req.request_id) {
        return Err(Error::Invalid);
    }
    Ok(receipt(store::finish(root, mid, sid, req).await?))
}
