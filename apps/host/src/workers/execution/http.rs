use super::{Service, store};
use crate::{
    lifecycle_contract::{AttemptKey, PermissionMode, RequestId, WorkerState},
    work_slices::store::{self as slices, Lookup},
};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{
        DefaultBodyLimit, Path, State,
        rejection::{BytesRejection, PathRejection},
    },
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use reylo::sqlx::{self, Row as _, SqliteConnection};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

const INVALID: &str = "invalid_request";
const STALE: &str = "stale_state";
const MISSING: &str = "mission_not_found";
type Body = std::result::Result<Bytes, BytesRejection>;
type Route<T> = std::result::Result<Path<T>, PathRejection>;
type Outcome<T> = sqlx::Result<std::result::Result<T, &'static str>>;

pub(crate) fn router(service: Service) -> Router {
    Router::new()
        .route("/v1/missions/{id}/workers", get(list))
        .route("/v1/missions/{id}/workers/permission-mode", put(mode))
        .route(
            "/v1/missions/{id}/workers/{attempt}/{operation}",
            post(control),
        )
        .route(
            "/v1/missions/{id}/workers/{attempt}/permissions/{permission}",
            post(permission),
        )
        .method_not_allowed_fallback(|| async { error(INVALID) })
        .layer(DefaultBodyLimit::max(32768))
        .with_state(service)
}

fn response(code: StatusCode, value: impl Serialize) -> Response {
    (code, [(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}
fn error(code: &str) -> Response {
    let status = match code {
        INVALID => StatusCode::BAD_REQUEST,
        MISSING | "attempt_not_found" | "permission_not_found" => StatusCode::NOT_FOUND,
        STALE | "idempotency_conflict" => StatusCode::CONFLICT,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    };
    response(status, json!({"code":code}))
}

fn parse<T: DeserializeOwned>(headers: HeaderMap, body: Body) -> Option<T> {
    let bytes = body.ok()?;
    let mime = headers
        .get(header::CONTENT_TYPE)?
        .to_str()
        .ok()?
        .split(';')
        .next()?
        .trim();
    if !mime.eq_ignore_ascii_case("application/json")
        || bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{')
    {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mode {
    request_id: String,
    permission_mode: PermissionMode,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    request_id: String,
    decision: String,
}

async fn mode(
    State(s): State<Service>,
    path: Route<String>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let (Ok(Path(mid)), Some(req)) = (path, parse::<Mode>(headers, body)) else {
        return error(INVALID);
    };
    command(s, mid, req.request_id, Action::Mode(req.permission_mode)).await
}

async fn control(
    State(s): State<Service>,
    path: Route<(String, String, String)>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let (Ok(Path((mid, id, op))), Some(req)) = (path, parse::<RequestId>(headers, body)) else {
        return error(INVALID);
    };
    if !matches!(
        op.as_str(),
        "pause" | "stop" | "resume" | "help" | "cancel" | "retry"
    ) {
        return error(INVALID);
    }
    let Some(id) = slices::uuid(&id) else {
        return error(INVALID);
    };
    command(s, mid, req.request_id, Action::Control(id, op)).await
}

async fn permission(
    State(s): State<Service>,
    path: Route<(String, String, String)>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let (Ok(Path((mid, id, p))), Some(req)) = (path, parse::<Decision>(headers, body)) else {
        return error(INVALID);
    };
    let (Some(id), Some(p)) = (slices::uuid(&id), slices::uuid(&p)) else {
        return error(INVALID);
    };
    if !matches!(req.decision.as_str(), "allow" | "deny") {
        return error(INVALID);
    }
    command(s, mid, req.request_id, Action::Answer(id, p, req.decision)).await
}

#[derive(Serialize)]
enum Action {
    Control(String, String),
    Answer(String, String, String),
    Mode(PermissionMode),
}

async fn command(s: Service, mid: String, request: String, action: Action) -> Response {
    let (Some(mid), Some(request_id)) = (slices::uuid(&mid), slices::uuid(&request)) else {
        return error(INVALID);
    };
    let request = request_id.clone();
    let changed_mission = mid.clone();
    let outcome = s
        .write(async move |c| {
            let transition = if let Action::Mode(new) = &action {
                let build: Option<String> = sqlx::query_scalar(
                    "SELECT build_id FROM build_authorizations WHERE mission_id=?1",
                )
                .bind(&mid)
                .fetch_optional(&mut *c)
                .await?;
                match build {
                    Some(build) => {
                        let old: PermissionMode =
                            store::parse(format!("\"{}\"", store::mode(&mut *c, &build).await?))?;
                        Some((old, *new))
                    }
                    None => None,
                }
            } else {
                None
            };
            Ok((issue(c, &mid, &request, action).await?, transition))
        })
        .await;
    match outcome {
        Ok((Ok(new), change)) => {
            if new && let Some((old, next)) = change {
                let broker = crate::harnesses::toolkits::codemode::approvals::ApprovalBroker::open(
                    (*s.db.0).clone(),
                );
                // Apply a committed change even if the requesting client goes away.
                let notified = tokio::spawn(async move {
                    broker
                        .on_permission_mode_changed(&changed_mission, old, next)
                        .await;
                })
                .await;
                if let Err(error) = notified {
                    tracing::warn!(event = "worker_mode_notification_failed", %error);
                }
            }
            response(
                if new {
                    StatusCode::ACCEPTED
                } else {
                    StatusCode::OK
                },
                RequestId { request_id },
            )
        }
        Ok((Err(code), _)) => error(code),
        Err(error_value) => {
            tracing::error!(event = "worker_command_failed", error = %error_value);
            error("store_unavailable")
        }
    }
}

async fn issue(
    c: &mut SqliteConnection,
    mid: &str,
    request: &str,
    action: Action,
) -> Outcome<bool> {
    let payload = serde_json::to_string(&action)
        .map_err(|_| sqlx::Error::Protocol("invalid worker command".into()))?;
    if let Some(previous) = sqlx::query_scalar::<_, String>(
        "SELECT payload FROM worker_commands WHERE mission_id=? AND request_id=?",
    )
    .bind(mid)
    .bind(request)
    .fetch_optional(&mut *c)
    .await?
    {
        return Ok(if payload == previous {
            Ok(false)
        } else {
            Err(if matches!(action, Action::Answer(..)) {
                STALE
            } else {
                "idempotency_conflict"
            })
        });
    }
    if !store::mission(&mut *c, mid).await? {
        return Ok(Err(MISSING));
    }
    let Some(ledger) = store::reconcile(&mut *c, mid).await? else {
        return Ok(Err(STALE));
    };
    let build = &ledger.build;
    let mut accepted = true;
    match action {
        Action::Mode(mode) => {
            let mode = store::mode_name(mode);
            let before = store::mode(&mut *c, build).await?;
            let narrowed = matches!(
                (before.as_str(), mode),
                ("full_access", "accept_edits" | "ask_for_approval")
                    | ("accept_edits", "ask_for_approval")
            );
            sqlx::query(
                "INSERT INTO worker_modes VALUES(?,?)
                       ON CONFLICT(build_id) DO UPDATE SET mode=excluded.mode",
            )
            .bind(build)
            .bind(mode)
            .execute(&mut *c)
            .await?;
            // Every policy change invalidates the old live session, including
            // broadening. Never carry a pending grant into a different mode.
            sqlx::query(
                "UPDATE worker_control SET intent='pause' WHERE intent IS NULL
                 AND attempt_id IN (SELECT attempt_id FROM lifecycle_worker_attempts
                  WHERE build_id=? AND state IN ('starting','running') AND (permission_mode!=? OR ?))",
            )
            .bind(build)
            .bind(mode)
            .bind(narrowed)
            .execute(&mut *c)
            .await?;
            sqlx::query(
                "UPDATE lifecycle_worker_attempts SET state='pausing'
                 WHERE build_id=? AND state IN ('starting','running') AND (permission_mode!=? OR ?)",
            )
            .bind(build)
            .bind(mode)
            .bind(narrowed)
            .execute(&mut *c)
            .await?;
            sqlx::query(
                "UPDATE lifecycle_worker_attempts SET permission_mode=? WHERE build_id=?
                       AND state='prepared'",
            )
            .bind(mode)
            .bind(build)
            .execute(&mut *c)
            .await?;
        }
        Action::Answer(id, p, decision) => {
            let Some((state, _)) = current(&mut *c, build, &id).await? else {
                return Ok(Err(absent(&mut *c, build, &id).await?));
            };
            if store::current_selection(&mut *c, mid, build, &id)
                .await?
                .is_none()
            {
                return Ok(Err(STALE));
            }
            if store::action_schema(&mut *c).await? {
                match store::decide(&mut *c, &id, &p, &decision).await? {
                    Ok(new) => accepted = new,
                    Err(code) => return Ok(Err(code)),
                }
            } else {
                // v10-only fake continuation for the legacy Full Access test
                // port. A restricted mode never accepts an unproven answer.
                if !sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS(SELECT 1 FROM worker_permissions
                     WHERE attempt_id=? AND permission_id=?)",
                )
                .bind(&id)
                .bind(&p)
                .fetch_one(&mut *c)
                .await?
                {
                    return Ok(Err("permission_not_found"));
                }
                if state != "waiting_permission"
                    || store::mode(&mut *c, build).await? != "full_access"
                    || sqlx::query(
                        "UPDATE worker_permissions SET decision=? WHERE attempt_id=?
                         AND permission_id=? AND decision IS NULL AND EXISTS (
                           SELECT 1 FROM worker_control WHERE attempt_id=? AND permission_id=?
                           AND safe=1 AND intent IS NULL)",
                    )
                    .bind(&decision)
                    .bind(&id)
                    .bind(&p)
                    .bind(&id)
                    .bind(&p)
                    .execute(&mut *c)
                    .await?
                    .rows_affected()
                        != 1
                {
                    return Ok(Err(STALE));
                }
                sqlx::query("UPDATE worker_control SET intent='resume' WHERE attempt_id=?")
                    .bind(&id)
                    .execute(&mut *c)
                    .await?;
            }
        }
        Action::Control(id, op) => {
            let held = crate::work_slices::adjustment::held_sqlx(&mut *c, build).await?;
            if let Lookup::Found(graph) = slices::lookup_sqlx(&mut *c, mid).await?
                && graph.slices.iter().any(|s| {
                    (s.retired || held.contains(&s.slice().id))
                        && s.attempt.as_ref().is_some_and(|a| a.attempt_id == id)
                })
            {
                return Ok(Err(STALE));
            }
            let Some((state, intent)) = current(&mut *c, build, &id).await? else {
                return Ok(Err(absent(&mut *c, build, &id).await?));
            };
            let live = matches!(state.as_str(), "starting" | "running" | "pausing");
            if op == "help" {
                if matches!(state.as_str(), "completed" | "cancelled") {
                    return Ok(Err(STALE));
                }
                sqlx::query(
                    "INSERT INTO worker_leader_notices(event_id,attempt_id,kind)
                     VALUES(?,?,'worker_help_requested') ON CONFLICT(attempt_id,kind) DO NOTHING",
                )
                .bind(uuid::Uuid::new_v4().to_string())
                .bind(&id)
                .execute(&mut *c)
                .await?;
            } else if op == "stop" {
                if !matches!(state.as_str(), "prepared" | "starting" | "running")
                    || intent.is_some()
                {
                    return Ok(Err(STALE));
                }
                sqlx::query("INSERT INTO worker_user_pauses VALUES(?)")
                    .bind(&id)
                    .execute(&mut *c)
                    .await?;
                if live {
                    sqlx::query("UPDATE worker_control SET intent='pause' WHERE attempt_id=?")
                        .bind(&id)
                        .execute(&mut *c)
                        .await?;
                    sqlx::query(
                        "UPDATE lifecycle_worker_attempts SET state='pausing' WHERE attempt_id=?",
                    )
                    .bind(&id)
                    .execute(&mut *c)
                    .await?;
                } else {
                    sqlx::query(
                        "UPDATE lifecycle_worker_attempts SET state='paused',version=version+1 WHERE attempt_id=?",
                    )
                    .bind(&id)
                    .execute(&mut *c)
                    .await?;
                }
            } else if op == "resume" {
                if !matches!(state.as_str(), "paused" | "interrupted") || intent.is_some() {
                    return Ok(Err(STALE));
                }
                if !store::resume_user_pause(&mut *c, build, &id).await? {
                    return Ok(Err(STALE));
                }
            } else {
                match (op.as_str(), state.as_str()) {
                    ("retry", "cancelled" | "failed" | "needs_attention") if intent.is_none() => {
                        let leader_taken_over = sqlx::query_scalar::<_, bool>(
                            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='work_slice_takeovers')",
                        )
                        .fetch_one(&mut *c)
                        .await?
                            && sqlx::query_scalar::<_, bool>(
                                "SELECT EXISTS(SELECT 1 FROM work_slice_takeovers WHERE attempt_id=? AND state='active')",
                            )
                            .bind(&id)
                            .fetch_one(&mut *c)
                            .await?;
                        if leader_taken_over
                            || sqlx::query_scalar::<_, bool>(
                                "SELECT EXISTS(SELECT 1 FROM lifecycle_current_workers x
                        JOIN lifecycle_integrations i USING(build_id,slice_id) WHERE x.attempt_id=?)
                        OR EXISTS(SELECT 1 FROM worker_runs WHERE attempt_id=? AND reaped=0)",
                            )
                            .bind(&id)
                            .bind(&id)
                            .fetch_one(&mut *c)
                            .await?
                        {
                            return Ok(Err(STALE));
                        }
                        sqlx::query("UPDATE worker_control SET intent='retry' WHERE attempt_id=?")
                            .bind(&id)
                            .execute(&mut *c)
                            .await?;
                    }
                    ("pause" | "cancel", _)
                        if live
                            && intent.as_deref() != Some("cancel")
                            && (intent.is_none() || op == "cancel") =>
                    {
                        sqlx::query("UPDATE worker_control SET intent=? WHERE attempt_id=?")
                            .bind(&op)
                            .bind(&id)
                            .execute(&mut *c)
                            .await?;
                        sqlx::query(
                            "UPDATE lifecycle_worker_attempts SET state='pausing' WHERE attempt_id=?",
                        )
                        .bind(&id)
                        .execute(&mut *c)
                        .await?;
                    }
                    ("pause", "prepared")
                    | ("cancel", "prepared" | "paused" | "interrupted" | "waiting_permission") => {
                        let cancel = op == "cancel";
                        sqlx::query("UPDATE worker_control SET intent=NULL WHERE attempt_id=?")
                            .bind(&id)
                            .execute(&mut *c)
                            .await?;
                        sqlx::query(
                            "UPDATE lifecycle_worker_attempts SET state=?,version=version+1,error_code=?
                               WHERE attempt_id=?",
                        )
                        .bind(if cancel { "cancelled" } else { "paused" })
                        .bind(cancel.then_some("user_cancelled"))
                        .bind(&id)
                        .execute(&mut *c)
                        .await?;
                    }
                    _ => return Ok(Err(STALE)),
                }
            }
        }
    }
    sqlx::query("INSERT INTO worker_commands VALUES(?,?,?)")
        .bind(mid)
        .bind(request)
        .bind(&payload)
        .execute(c)
        .await?;
    Ok(Ok(accepted))
}

async fn absent(c: &mut SqliteConnection, build: &str, id: &str) -> sqlx::Result<&'static str> {
    let archived: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM lifecycle_worker_attempts WHERE build_id=? AND attempt_id=?)",
    )
    .bind(build)
    .bind(id)
    .fetch_one(c)
    .await?;
    Ok(if archived { STALE } else { "attempt_not_found" })
}

async fn current(
    c: &mut SqliteConnection,
    build: &str,
    id: &str,
) -> sqlx::Result<Option<(String, Option<String>)>> {
    sqlx::query_as(
        "SELECT state,intent FROM lifecycle_current_workers
        JOIN lifecycle_worker_attempts USING(attempt_id,build_id,slice_id,project_id)
        JOIN worker_control USING(attempt_id) WHERE build_id=? AND attempt_id=?",
    )
    .bind(build)
    .bind(id)
    .fetch_optional(c)
    .await
}

async fn list(State(s): State<Service>, path: Route<String>) -> Response {
    let Some(mid) = path.ok().and_then(|p| slices::uuid(&p.0)) else {
        return error(INVALID);
    };
    match s.write(async move |c| snapshot(c, &mid).await).await {
        Ok(Ok(workers)) => response(StatusCode::OK, json!({"workers":workers})),
        Ok(Err(code)) => error(code),
        Err(error_value) => {
            tracing::error!(event = "workers_snapshot_failed", error = %error_value);
            error("store_unavailable")
        }
    }
}

async fn snapshot(c: &mut SqliteConnection, mid: &str) -> Outcome<Vec<Value>> {
    if !store::mission(&mut *c, mid).await? {
        return Ok(Err(MISSING));
    }
    store::reconcile(&mut *c, mid).await?;
    let mut workers = Vec::new();
    if let Lookup::Found(graph) = slices::lookup_sqlx(&mut *c, mid).await? {
        for item in graph.slices {
            let slice = item.slice();
            let Some(a) = item.attempt else { continue };
            if let Some(row) = sqlx::query(
                "SELECT w.state,w.permission_mode,w.error_code,p.permission_id,p.summary,k.selection_json
                 FROM lifecycle_current_workers x
                 JOIN lifecycle_worker_attempts w USING(attempt_id,build_id,slice_id,project_id)
                 JOIN worker_control k USING(attempt_id)
                 LEFT JOIN worker_permissions p ON p.attempt_id=k.attempt_id AND p.permission_id=k.permission_id
                   AND p.decision IS NULL AND w.state='waiting_permission'
                 WHERE x.attempt_id=? AND x.build_id=? AND x.slice_id=? AND x.project_id=?",
            )
            .bind(&a.attempt_id)
            .bind(&graph.build_id)
            .bind(&slice.id)
            .bind(&slice.project_id)
            .fetch_optional(&mut *c)
            .await?
            {
                let key = AttemptKey {
                    attempt_id: a.attempt_id.clone(),
                    build_id: graph.build_id.clone(),
                    slice_id: slice.id.clone(),
                    project_id: slice.project_id.clone(),
                };
                let state: WorkerState =
                    store::parse(format!("\"{}\"", row.try_get::<String, _>(0)?))?;
                let mode: PermissionMode =
                    store::parse(format!("\"{}\"", row.try_get::<String, _>(1)?))?;
                let error_code: Option<String> = row.try_get(2)?;
                let pending = row
                    .try_get::<Option<String>, _>(3)?
                    .zip(row.try_get::<Option<String>, _>(4)?)
                    .map(|(id, summary)| json!({"permission_id":id,"summary":summary}));
                let frozen = store::parse(row.try_get(5)?)?;
                let selection = slices::selection_view(&frozen, slice.worker.is_some(), true);
                let mut row = json!({
                    "attempt": key,
                    "state": state,
                    "permission_mode": mode,
                    "selection": selection,
                    "error_code": error_code,
                    "pending_permission": pending,
                });
                // Keep the live process charged to capacity. The public state
                // reports the blocking request; a pause is not yet proven.
                if let Some((id, summary)) = store::pending_action(&mut *c, &a.attempt_id).await? {
                    row["state"] = json!("waiting_permission");
                    row["pending_permission"] = json!({"permission_id":id,"summary":summary});
                }
                workers.push(row);
            }
        }
    }
    Ok(Ok(workers))
}
