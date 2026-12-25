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
        .route(
            "/v1/missions/{id}/orchestration/submission",
            get(orchestration_submission),
        )
        .layer(axum::middleware::map_response(no_store))
        .with_state(s)
}
async fn no_store(mut r: Response) -> Response {
    r.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}
impl Fault {
    fn status(&self) -> StatusCode {
        match self.code() {
            "invalid_request" => StatusCode::BAD_REQUEST,
            "request_too_large" => StatusCode::PAYLOAD_TOO_LARGE,
            "mission_not_found" | "turn_not_found" | "specification_not_found" => {
                StatusCode::NOT_FOUND
            }
            "unknown_agent"
            | "agent_unavailable"
            | "unsupported_configuration"
            | "profile_mismatch"
            | "policy_unsupported"
            | "contract_freeze_check_unavailable"
            | "contract_freeze_check_snapshot_missing" => StatusCode::UNPROCESSABLE_ENTITY,
            "store_unavailable" => StatusCode::SERVICE_UNAVAILABLE,
            _ => StatusCode::CONFLICT,
        }
    }

    fn reference_error(self, reason: &'static str, id: Option<&str>) -> Response {
        let mut body = json!({"code":self.code(),"reason":reason});
        if let Some(id) = id {
            body["reference_id"] = json!(id);
        }
        (self.status(), Json(body)).into_response()
    }

    fn reference_storage(self) -> Response {
        match self.code() {
            "store_unavailable" => self.reference_error("reference_store_unavailable", None),
            _ => self.into_response(),
        }
    }
}

impl IntoResponse for Fault {
    fn into_response(self) -> Response {
        let code = self.code();
        let status = self.status();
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
    Ok(body_and_wire::<T>(request, limit).await?.0)
}

async fn body_and_wire<T: DeserializeOwned + Serialize>(
    request: Request,
    limit: usize,
) -> ResultOf<(T, Value)> {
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
    Ok((parsed, wire))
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
    s.read_sqlx(async move |db| {
        let Some(key) = o.replay_sqlx(db).await? else {
            return Ok(None);
        };
        Ok(Some(store::turn_sqlx(db, &o.mission, &key).await?))
    })
    .await
}
async fn prior_revision(s: &Specify, o: &Op) -> ResultOf<Option<SpecificationRevision>> {
    let o = o.clone();
    s.read_sqlx(async move |db| store::replay_revision_sqlx(db, &o).await)
        .await
}
async fn conversation(
    State(s): State<Specify>,
    Path(id): Path<String>,
) -> ResultOf<Json<MissionConversation>> {
    let m = s.mission(&context::uuid(&id)?).await?;
    Ok(Json(
        s.read_sqlx(async move |db| store::conversation(db, &m).await)
            .await?,
    ))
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
    if let Some(build) = &mut q.recovery_build_id {
        *build = context::uuid(build)?;
    }
    if let Some(v) = &mut q.selection {
        context::selection(v)?;
    }
    let identity = op(&id, &q.request_id, "turn", &q)?;
    let _guard = s.0.accepting.lock().await;
    if let Some(t) = prior_turn(&s, &identity).await? {
        return Ok((StatusCode::OK, Json(t)));
    }
    let m = s.mission(&id).await?;
    let check = m.clone();
    let requested = q.selection.clone();
    let selection = s
        .read_sqlx(async move |db| {
            store::channel_sqlx(db, &check.mission_id)
                .await?
                .message_revision()?;
            store::idle(db, &check).await?;
            match requested {
                Some(v) => Ok(v),
                None => store::latest_selection(db, &check).await,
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
        .write_sqlx(move |db| {
            Box::pin(async move { store::accept(db, &m, &identity, &q, &resolved).await })
        })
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
    let mission = s.mission(&id).await?;
    let kickoff = q.expected_turn_id == mission.conversation_id;
    let objective = kickoff.then(|| mission.brief.objective.clone());
    let mut t = match prior_turn(&s, &identity).await? {
        Some(t) => t,
        None => {
            let target = if kickoff {
                if !matches!(
                    mission.leader_attempt.status,
                    LeaderAttemptStatus::Queued | LeaderAttemptStatus::Running
                ) {
                    return Err(Fault::Code("turn_conflict"));
                }
                mission.leader_attempt.attempt_id
            } else {
                q.expected_turn_id.clone()
            };
            s.write_sqlx(move |db| {
                Box::pin(async move {
                    store::cancel(db, &identity, &target, &mission.conversation_id).await
                })
            })
            .await?
        }
    };
    // No Client-held stop sender. Dropping this waiter does not change durable cancellation.
    let target = t.turn_id.clone();
    while t.status == MissionTurnStatus::Running {
        tokio::time::sleep(Duration::from_millis(25)).await;
        let m = id.clone();
        let target = target.clone();
        t = s
            .read_sqlx(async move |db| store::turn_sqlx(db, &m, &target).await)
            .await?;
    }
    if let Some(objective) = objective {
        // The approval supervisor owns the kickoff wrapper. Wait for it to
        // release the single-turn admission gate before acknowledging Stop.
        loop {
            let current = s.mission(&id).await?.leader_attempt;
            if current.attempt_id != target
                || !matches!(
                    current.status,
                    LeaderAttemptStatus::Queued | LeaderAttemptStatus::Running
                )
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        t.turn_id = q.expected_turn_id;
        t.origin = MissionTurnOrigin::Approval;
        t.request_id = None;
        t.user_text = objective;
        t.activity = None;
    }
    Ok(Json(t))
}
#[derive(Serialize)]
struct ReviewState {
    #[serde(flatten)]
    specification: MissionSpecification,
    #[serde(skip_serializing_if = "Option::is_none")]
    requested_build_revision: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    orchestration_submission: Option<OrchestrationSubmission>,
}

async fn specification(
    State(s): State<Specify>,
    Path(id): Path<String>,
) -> ResultOf<Json<ReviewState>> {
    let id = context::uuid(&id)?;
    s.mission(&id).await?;
    let has_review_requests = s.0.unified.get().is_some() || s.0.tools.get().is_some();
    let state = s
        .read_sqlx(async move |db| {
            let specification = store::specification_sqlx(db, &id).await?;
            let requested_build_revision = if has_review_requests {
                reylo::sqlx::query_scalar(
                    "SELECT revision FROM toolkit_build_requests r
                     JOIN mission_delivery_gate g USING(mission_id)
                     WHERE r.mission_id=? AND r.revision=g.spec_revision AND g.build_id IS NULL",
                )
                .bind(&id)
                .fetch_optional(&mut *db)
                .await?
            } else {
                None
            };
            let orchestration_submission = store::submission_sqlx(&mut *db, &id).await?;
            Ok(ReviewState {
                orchestration_submission,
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
    let revision = s
        .read_sqlx(async move |db| store::revision_sqlx(db, &id, n).await)
        .await?;
    Ok(Json(revision))
}
async fn preview(
    State(s): State<Specify>,
    Path((id, n)): Path<(String, String)>,
) -> ResultOf<Json<Value>> {
    let id = context::uuid(&id)?;
    let n = revision_number(&n)?;
    s.mission(&id).await?;
    let body = s
        .read_sqlx(async move |db| {
            let revision = store::revision_sqlx(db, &id, n).await?;
            let references = references::load_sqlx(db, &id, n).await?;
            let mut body = json!({ "references": references });
            if let Some(snapshot) = references::load_check(db, &revision).await? {
                body["verification_check_snapshot"] = serde_json::to_value(snapshot)?;
            }
            Ok(body)
        })
        .await?;
    Ok(Json(body))
}

// Capture returns one Fault for the entire batch, not an index. Retain
// only an unambiguous, printable ID from the already compared wire object.
// Never probe a checkout again or guess which of several selections failed.
fn sole_reference_id(wire: &Value) -> Option<String> {
    let [item] = wire.get("references")?.as_array()?.as_slice() else {
        return None;
    };
    let id = item.get("id")?.as_str()?;
    ((1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')))
    .then(|| id.to_owned())
}

fn capture_failure(fault: Fault, id: Option<&str>) -> Response {
    let reason = match (fault.code(), id) {
        ("invalid_request", Some(_)) => "reference_invalid_or_unreadable",
        ("invalid_request", None) => "reference_batch_invalid_or_unreadable",
        ("request_too_large", Some(_)) => "reference_budget_exceeded",
        ("request_too_large", None) => "reference_batch_budget_exceeded",
        ("store_unavailable", _) => {
            return fault.reference_error("reference_capture_unavailable", None);
        }
        // The writer owns conflicts, including the stale specification body.
        _ => return fault.into_response(),
    };
    fault.reference_error(reason, id)
}

async fn save_referenced(
    State(s): State<Specify>,
    Path(id): Path<String>,
    request: Request,
) -> axum::response::Result<(StatusCode, Json<references::Preview>)> {
    let id = context::uuid(&id)?;
    let (mut q, wire) = body_and_wire::<references::Draft>(request, 128 * 1024)
        .await
        .map_err(|fault| match fault.code() {
            "request_too_large" => fault.reference_error("reference_request_too_large", None),
            "invalid_request" => fault.reference_error("invalid_reference_request", None),
            _ => fault.into_response(),
        })?;
    let reference_id = sole_reference_id(&wire);
    drop(wire);
    q.request_id = context::uuid(&q.request_id)?;
    context::validate_content(&mut q.content)?;
    // The existing SQL kind is "save". Required references (even []) keep
    // the replay identity distinct from the original Markdown-only payload.
    let identity = op(&id, &q.request_id, "save", &q)?;
    let guard = s.0.resolving.lock().await;
    let check = identity.clone();
    if let Some(previous) = s
        .read_sqlx(async move |db| references::replay(db, &check).await)
        .await
        .map_err(Fault::reference_storage)?
    {
        return Ok((StatusCode::OK, Json(previous)));
    }
    let m = s.mission(&id).await?;
    context::scope(&q.content, &m)?;
    s.writable_hint(&m).await?;
    let captured = tokio::time::timeout(
        Duration::from_secs(30),
        references::capture(&s, m, q.expected_revision, q.content, Some(q.references)),
    )
    .await
    .map_err(|_| STORE.reference_error("reference_capture_timeout", None))?
    .map_err(|fault| capture_failure(fault, reference_id.as_deref()))?;
    let (created, preview) = s
        .write_sqlx(move |db| Box::pin(async move { captured.save(db, &identity).await }))
        .await
        .map_err(Fault::reference_storage)?;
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
        .write_sqlx(move |db| {
            Box::pin(async move {
                store::save_sqlx(db, &identity, q.expected_revision, &q.content).await
            })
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
        s.write_sqlx(move |db| {
            Box::pin(async move { store::approve(db, &identity, q.revision).await })
        })
        .await?,
    ))
}

async fn orchestration_submission(
    State(s): State<Specify>,
    Path(id): Path<String>,
) -> ResultOf<Json<Value>> {
    let id = context::uuid(&id)?;
    let mission = s.mission(&id).await?;
    let root = s.0.root.clone();
    Ok(Json(
        s.read_sqlx(async move |db| {
            if let Some((submission, mode)) = store::approved_submission_sqlx(db, &id).await? {
                let mut value = serde_json::to_value(submission)?;
                value["approved_mode"] = serde_json::to_value(mode)?;
                return Ok(value);
            }
            let Some(submission) = store::submission_sqlx(db, &id).await? else {
                return Ok(Value::Null);
            };
            let (_keep, stop) = tokio::sync::watch::channel(false);
            let blocker = super::references::max_parallel_blocker(
                db,
                &root,
                &mission,
                submission.revision,
                &stop,
            )
            .await?;
            let mut value = serde_json::to_value(submission)?;
            if let Some(code) = blocker {
                value["max_blocker"] = serde_json::Value::String(code.to_owned());
            }
            Ok(value)
        })
        .await?,
    ))
}
