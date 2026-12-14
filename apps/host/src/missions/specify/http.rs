use super::{
    Fault, INVALID, LARGE, ResultOf, STORE, Specify, context, references,
    store::{self, Op},
};
use axum::{
    Json, Router,
    body::to_bytes,
    extract::{Path, Request, State},
    http::{HeaderValue, StatusCode, header::CACHE_CONTROL},
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use sakti_protocol::*;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::time::Duration;

pub(crate) fn router(s: Specify) -> Router {
    Router::new()
        .route("/v1/missions/{id}/conversation", get(conversation))
        .route("/v1/missions/{id}/turns", post(submit))
        .route("/v1/missions/{id}/turns/cancel", post(cancel))
        .route(
            "/v1/missions/{id}/specification",
            get(specification).put(save),
        )
        .route(
            "/v1/missions/{id}/specification/revisions/{n}",
            get(revision),
        )
        .route(
            "/v1/missions/{id}/specification/referenced-revision",
            put(save_referenced),
        )
        .route(
            "/v1/missions/{id}/specification/revisions/{n}/references",
            get(preview),
        )
        .route("/v1/missions/{id}/specification/approval", post(approve))
        .layer(axum::middleware::map_response(no_store))
        .with_state(s)
}
async fn no_store(mut r: Response) -> Response {
    r.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}
impl IntoResponse for Fault {
    fn into_response(self) -> Response {
        let code = self.code();
        let status = match code {
            "invalid_request" => StatusCode::BAD_REQUEST,
            "request_too_large" => StatusCode::PAYLOAD_TOO_LARGE,
            "mission_not_found" | "turn_not_found" | "specification_not_found" => {
                StatusCode::NOT_FOUND
            }
            "unknown_agent"
            | "agent_unavailable"
            | "unsupported_configuration"
            | "profile_mismatch"
            | "policy_unsupported" => StatusCode::UNPROCESSABLE_ENTITY,
            "store_unavailable" => StatusCode::SERVICE_UNAVAILABLE,
            _ => StatusCode::CONFLICT,
        };
        match self {
            Fault::Stale(specification) => (
                status,
                Json(json!({"code":code,"specification":specification})),
            )
                .into_response(),
            _ => (status, Json(json!({"code":code}))).into_response(),
        }
    }
}
async fn body<T: DeserializeOwned + Serialize>(request: Request, limit: usize) -> ResultOf<T> {
    let data = to_bytes(request.into_body(), limit).await.map_err(|e| {
        use std::error::Error;
        if e.source()
            .is_some_and(|s| s.is::<http_body_util::LengthLimitError>())
        {
            LARGE
        } else {
            INVALID
        }
    })?;
    // Deserialize from the bytes as well as comparing the object: reject duplicate/unknown keys
    // and distinguish required explicit nullable fields from missing optional fields.
    let parsed: T = serde_json::from_slice(&data).map_err(|_| INVALID)?;
    let wire: Value = serde_json::from_slice(&data).map_err(|_| INVALID)?;
    if serde_json::to_value(&parsed)? != wire {
        return Err(INVALID);
    }
    Ok(parsed)
}
fn op<T: Serialize>(mission: &str, id: &str, kind: &'static str, payload: &T) -> ResultOf<Op> {
    Ok(Op {
        id: context::uuid(id)?,
        mission: mission.to_owned(),
        kind,
        payload: serde_json::to_string(payload)?,
    })
}
async fn prior_turn(s: &Specify, o: &Op) -> ResultOf<Option<MissionTurn>> {
    let o = o.clone();
    s.read(move |c| {
        o.replay(c)?
            .map(|key| store::turn(c, &o.mission, &key))
            .transpose()
    })
    .await
}
async fn prior_revision(s: &Specify, o: &Op) -> ResultOf<Option<SpecificationRevision>> {
    let o = o.clone();
    s.read(move |c| store::replay_revision(c, &o)).await
}
async fn conversation(
    State(s): State<Specify>,
    Path(id): Path<String>,
) -> ResultOf<Json<MissionConversation>> {
    let m = s.mission(&context::uuid(&id)?).await?;
    Ok(Json(s.read(move |c| store::conversation(c, &m)).await?))
}
async fn submit(
    State(s): State<Specify>,
    Path(id): Path<String>,
    request: Request,
) -> ResultOf<(StatusCode, Json<MissionTurn>)> {
    let id = context::uuid(&id)?;
    let mut q: SubmitMissionTurn = body(request, 65536).await?;
    if q.text.len() > 8192 {
        return Err(LARGE);
    }
    if q.text.trim().is_empty() {
        return Err(INVALID);
    }
    q.request_id = context::uuid(&q.request_id)?;
    if let Some(v) = &mut q.selection {
        context::selection(v)?;
    }
    let identity = op(&id, &q.request_id, "turn", &q)?;
    let _guard = s.0.accepting.lock().await;
    if let Some(t) = prior_turn(&s, &identity).await? {
        return Ok((StatusCode::OK, Json(t)));
    }
    let m = s.mission(&id).await?;
    s.writable_hint(&m).await?;
    let check = m.clone();
    let requested = q.selection.clone();
    let selection = s
        .read(move |c| {
            store::editable(c, &check.mission_id)?;
            store::idle(c, &check)?;
            match requested {
                Some(v) => Ok(v),
                None => store::latest_selection(c, &check),
            }
        })
        .await?;
    let resolved = (s.0.ports.validate_agent)(selection.clone())
        .await
        .map_err(Fault::port)?;
    if resolved != selection {
        return Err(Fault::Code("unsupported_configuration"));
    }
    let (new, t) = s
        .write(move |c| store::accept(c, &m, &identity, &q, &resolved))
        .await?;
    s.0.wake.notify_one();
    Ok((
        if new {
            StatusCode::ACCEPTED
        } else {
            StatusCode::OK
        },
        Json(t),
    ))
}
async fn cancel(
    State(s): State<Specify>,
    Path(id): Path<String>,
    request: Request,
) -> ResultOf<Json<MissionTurn>> {
    let id = context::uuid(&id)?;
    let mut q: CancelMissionTurn = body(request, 65536).await?;
    q.request_id = context::uuid(&q.request_id)?;
    q.expected_turn_id = context::uuid(&q.expected_turn_id)?;
    let identity = op(&id, &q.request_id, "cancel", &q)?;
    let t = match prior_turn(&s, &identity).await? {
        Some(t) => t,
        None => {
            let m = s.mission(&id).await?;
            let target = q.expected_turn_id.clone();
            s.write(move |c| store::cancel(c, &identity, &target, &m.conversation_id))
                .await?
        }
    };
    if t.status != MissionTurnStatus::Running {
        return Ok(Json(t));
    }
    // No Client-held stop sender. Dropping this waiter does not change durable cancellation.
    loop {
        tokio::time::sleep(Duration::from_millis(25)).await;
        let m = id.clone();
        let target = q.expected_turn_id.clone();
        let t = s.read(move |c| store::turn(c, &m, &target)).await?;
        if t.status != MissionTurnStatus::Running {
            return Ok(Json(t));
        }
    }
}
#[derive(Serialize)]
struct ReviewState {
    #[serde(flatten)]
    specification: MissionSpecification,
    #[serde(skip_serializing_if = "Option::is_none")]
    requested_build_revision: Option<u32>,
}

async fn specification(
    State(s): State<Specify>,
    Path(id): Path<String>,
) -> ResultOf<Json<ReviewState>> {
    let id = context::uuid(&id)?;
    s.mission(&id).await?;
    let managed = s.0.tools.get().is_some();
    let state = s
        .read(move |c| {
            let specification = store::specification(c, &id)?;
            let requested_build_revision = if managed {
                use rusqlite::OptionalExtension;
                c.query_row(
                    "SELECT revision FROM toolkit_build_requests r
                     JOIN mission_delivery_gate g USING(mission_id)
                     WHERE r.mission_id=? AND r.revision=g.spec_revision AND g.build_id IS NULL",
                    [&id],
                    |r| r.get(0),
                )
                .optional()?
            } else {
                None
            };
            Ok(ReviewState {
                specification,
                requested_build_revision,
            })
        })
        .await?;
    Ok(Json(state))
}
fn revision_number(n: &str) -> ResultOf<u32> {
    n.parse::<u32>()
        .ok()
        .filter(|&v| v != 0 && v.to_string() == n)
        .ok_or(INVALID)
}

async fn revision(
    State(s): State<Specify>,
    Path((id, n)): Path<(String, String)>,
) -> ResultOf<Json<SpecificationRevision>> {
    let id = context::uuid(&id)?;
    let n = revision_number(&n)?;
    s.mission(&id).await?;
    Ok(Json(s.read(move |c| store::revision(c, &id, n)).await?))
}
async fn preview(
    State(s): State<Specify>,
    Path((id, n)): Path<(String, String)>,
) -> ResultOf<Json<Value>> {
    let id = context::uuid(&id)?;
    let n = revision_number(&n)?;
    s.mission(&id).await?;
    let references = s
        .read(move |c| {
            store::revision(c, &id, n)?;
            references::load(c, &id, n)
        })
        .await?;
    Ok(Json(json!({ "references": references })))
}

async fn save_referenced(
    State(s): State<Specify>,
    Path(id): Path<String>,
    request: Request,
) -> ResultOf<(StatusCode, Json<references::Preview>)> {
    let id = context::uuid(&id)?;
    let mut q: references::Draft = body(request, 128 * 1024).await?;
    q.request_id = context::uuid(&q.request_id)?;
    context::validate_content(&mut q.content)?;
    // The existing SQL kind is "save". Required references (even []) keep
    // the replay identity distinct from the original Markdown-only payload.
    let identity = op(&id, &q.request_id, "save", &q)?;
    let guard = s.0.resolving.lock().await;
    let check = identity.clone();
    if let Some(previous) = s.read(move |c| references::replay(c, &check)).await? {
        return Ok((StatusCode::OK, Json(previous)));
    }
    let m = s.mission(&id).await?;
    context::scope(&q.content, &m)?;
    s.writable_hint(&m).await?;
    let captured = tokio::time::timeout(Duration::from_secs(30), references::capture(&s, m, q))
        .await
        .map_err(|_| STORE)??;
    let (created, preview) = s.write(move |c| captured.save(c, &identity)).await?;
    drop(guard);
    let status = if created {
        s.materialize(preview.specification.clone()).await;
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(preview)))
}

async fn save(
    State(s): State<Specify>,
    Path(id): Path<String>,
    request: Request,
) -> ResultOf<(StatusCode, Json<SpecificationRevision>)> {
    let id = context::uuid(&id)?;
    let mut q: SaveSpecification = body(request, 128 * 1024).await?;
    q.request_id = context::uuid(&q.request_id)?;
    context::validate_content(&mut q.content)?;
    let identity = op(&id, &q.request_id, "save", &q)?;
    if let Some(r) = prior_revision(&s, &identity).await? {
        return Ok((StatusCode::OK, Json(r)));
    }
    let m = s.mission(&id).await?;
    context::scope(&q.content, &m)?;
    s.writable_hint(&m).await?;
    let (new, r) = s
        .write(move |c| {
            store::save(
                c,
                &id,
                q.expected_revision,
                &q.content,
                Some(&identity),
                None,
            )
        })
        .await?;
    s.materialize(r.clone()).await;
    Ok((
        if new {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        Json(r),
    ))
}
async fn approve(
    State(s): State<Specify>,
    Path(id): Path<String>,
    request: Request,
) -> ResultOf<Json<SpecificationRevision>> {
    let id = context::uuid(&id)?;
    let mut q: ApproveSpecification = body(request, 128 * 1024).await?;
    q.request_id = context::uuid(&q.request_id)?;
    if q.revision == 0 {
        return Err(INVALID);
    }
    let identity = op(&id, &q.request_id, "approve", &q)?;
    if let Some(r) = prior_revision(&s, &identity).await? {
        return Ok(Json(r));
    }
    let m = s.mission(&id).await?;
    s.writable_hint(&m).await?;
    Ok(Json(
        s.write(move |c| store::approve(c, &identity, q.revision))
            .await?,
    ))
}
