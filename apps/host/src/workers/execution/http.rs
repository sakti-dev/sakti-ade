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
use rusqlite::{Connection, OptionalExtension, Result, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

const INVALID: &str = "invalid_request";
const STALE: &str = "stale_state";
const MISSING: &str = "mission_not_found";
type Body = Result<Bytes, BytesRejection>;
type Route<T> = Result<Path<T>, PathRejection>;
type Outcome<T> = Result<Result<T, &'static str>>;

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
        .write(move |c| {
            let transition = if let Action::Mode(new) = &action {
                let build = c
                    .query_row(
                        "SELECT build_id FROM build_authorizations WHERE mission_id=?1",
                        [&mid],
                        |r| r.get::<_, String>(0),
                    )
                    .optional()?;
                build
                    .map(|build| {
                        store::mode(c, &build)
                            .and_then(|v| store::parse(format!("\"{v}\"")))
                            .map(|old| (old, *new))
                    })
                    .transpose()?
            } else {
                None
            };
            Ok((issue(c, &mid, &request, action)?, transition))
        })
        .await;
    match outcome {
        Ok((Ok(new), change)) => {
            if new && let Some((old, next)) = change {
                crate::harnesses::toolkits::codemode::approvals::ApprovalBroker::open(
                    (*s.db.0).clone(),
                )
                .on_permission_mode_changed(&changed_mission, old, next);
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
        Err(_) => error("store_unavailable"),
    }
}

fn issue(c: &Connection, mid: &str, request: &str, action: Action) -> Outcome<bool> {
    let payload = serde_json::to_string(&action).map_err(|_| rusqlite::Error::InvalidQuery)?;
    if let Some(previous) = c
        .query_row(
            "SELECT payload FROM worker_commands WHERE mission_id=? AND request_id=?",
            [mid, request],
            |r| r.get::<_, String>(0),
        )
        .optional()?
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
    if !store::mission(c, mid)? {
        return Ok(Err(MISSING));
    }
    let Some(ledger) = store::reconcile(c, mid)? else {
        return Ok(Err(STALE));
    };
    let build = &ledger.build;
    let mut accepted = true;
    match action {
        Action::Mode(mode) => {
            let mode = store::mode_name(mode);
            let before = store::mode(c, build)?;
            let narrowed = matches!(
                (before.as_str(), mode),
                ("full_access", "accept_edits" | "ask_for_approval")
                    | ("accept_edits", "ask_for_approval")
            );
            c.execute(
                "INSERT INTO worker_modes VALUES(?,?)
                       ON CONFLICT(build_id) DO UPDATE SET mode=excluded.mode",
                params![build, mode],
            )?;
            // Every policy change invalidates the old live session, including
            // broadening. Never carry a pending grant into a different mode.
            c.execute(
                "UPDATE worker_control SET intent='pause' WHERE intent IS NULL
                 AND attempt_id IN (SELECT attempt_id FROM lifecycle_worker_attempts
                  WHERE build_id=? AND state IN ('starting','running') AND (permission_mode!=? OR ?))",
                params![build, mode, narrowed],
            )?;
            c.execute(
                "UPDATE lifecycle_worker_attempts SET state='pausing'
                 WHERE build_id=? AND state IN ('starting','running') AND (permission_mode!=? OR ?)",
                params![build, mode, narrowed],
            )?;
            c.execute(
                "UPDATE lifecycle_worker_attempts SET permission_mode=? WHERE build_id=?
                       AND state='prepared'",
                params![mode, build],
            )?;
        }
        Action::Answer(id, p, decision) => {
            let Some((state, _)) = current(c, build, &id)? else {
                return Ok(Err(absent(c, build, &id)?));
            };
            if store::current_selection(c, mid, build, &id)?.is_none() {
                return Ok(Err(STALE));
            }
            if store::action_schema(c)? {
                match store::decide(c, &id, &p, &decision)? {
                    Ok(new) => accepted = new,
                    Err(code) => return Ok(Err(code)),
                }
            } else {
                // v10-only fake continuation for the legacy Full Access test
                // port. A restricted mode never accepts an unproven answer.
                if !c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM worker_permissions
                     WHERE attempt_id=? AND permission_id=?)",
                    [&id, &p],
                    |r| r.get::<_, bool>(0),
                )? {
                    return Ok(Err("permission_not_found"));
                }
                if state != "waiting_permission"
                    || store::mode(c, build)? != "full_access"
                    || c.execute(
                        "UPDATE worker_permissions SET decision=? WHERE attempt_id=?
                         AND permission_id=? AND decision IS NULL AND EXISTS (
                           SELECT 1 FROM worker_control WHERE attempt_id=? AND permission_id=?
                           AND safe=1 AND intent IS NULL)",
                        params![decision, id, p, id, p],
                    )? != 1
                {
                    return Ok(Err(STALE));
                }
                c.execute(
                    "UPDATE worker_control SET intent='resume' WHERE attempt_id=?",
                    [id],
                )?;
            }
        }
        Action::Control(id, op) => {
            let held = crate::work_slices::adjustment::held(c, build)?;
            if let Lookup::Found(graph) = slices::lookup(c, mid)?
                && graph.slices.iter().any(|s| {
                    (s.retired || held.contains(&s.slice().id))
                        && s.attempt.as_ref().is_some_and(|a| a.attempt_id == id)
                })
            {
                return Ok(Err(STALE));
            }
            let Some((state, intent)) = current(c, build, &id)? else {
                return Ok(Err(absent(c, build, &id)?));
            };
            let live = matches!(state.as_str(), "starting" | "running" | "pausing");
            if op == "help" {
                if matches!(state.as_str(), "completed" | "cancelled") {
                    return Ok(Err(STALE));
                }
                c.execute(
                    "INSERT INTO worker_leader_notices(event_id,attempt_id,kind)
                     VALUES(?,?,'worker_help_requested') ON CONFLICT(attempt_id,kind) DO NOTHING",
                    params![uuid::Uuid::new_v4().to_string(), id],
                )?;
            } else if op == "stop" {
                if !matches!(state.as_str(), "prepared" | "starting" | "running")
                    || intent.is_some()
                {
                    return Ok(Err(STALE));
                }
                c.execute("INSERT INTO worker_user_pauses VALUES(?)", [&id])?;
                if live {
                    c.execute(
                        "UPDATE worker_control SET intent='pause' WHERE attempt_id=?",
                        [&id],
                    )?;
                    c.execute(
                        "UPDATE lifecycle_worker_attempts SET state='pausing' WHERE attempt_id=?",
                        [&id],
                    )?;
                } else {
                    c.execute(
                        "UPDATE lifecycle_worker_attempts SET state='paused',version=version+1 WHERE attempt_id=?",
                        [&id],
                    )?;
                }
            } else if op == "resume" {
                if !matches!(state.as_str(), "paused" | "interrupted") || intent.is_some() {
                    return Ok(Err(STALE));
                }
                if !store::resume_user_pause(c, build, &id)? {
                    return Ok(Err(STALE));
                }
            } else {
                match (op.as_str(), state.as_str()) {
                    ("retry", "cancelled" | "failed" | "needs_attention") if intent.is_none() => {
                        let leader_taken_over = c
                            .query_row(
                                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='work_slice_takeovers')",
                                [],
                                |r| r.get::<_, bool>(0),
                            )?
                            && c.query_row(
                                "SELECT EXISTS(SELECT 1 FROM work_slice_takeovers WHERE attempt_id=? AND state='active')",
                                [&id],
                                |r| r.get::<_, bool>(0),
                            )?;
                        if leader_taken_over
                            || c.query_row(
                                "SELECT EXISTS(SELECT 1 FROM lifecycle_current_workers x
                        JOIN lifecycle_integrations i USING(build_id,slice_id) WHERE x.attempt_id=?)
                        OR EXISTS(SELECT 1 FROM worker_runs WHERE attempt_id=? AND reaped=0)",
                                [&id, &id],
                                |r| r.get::<_, bool>(0),
                            )?
                        {
                            return Ok(Err(STALE));
                        }
                        c.execute(
                            "UPDATE worker_control SET intent='retry' WHERE attempt_id=?",
                            [id],
                        )?;
                    }
                    ("pause" | "cancel", _)
                        if live
                            && intent.as_deref() != Some("cancel")
                            && (intent.is_none() || op == "cancel") =>
                    {
                        c.execute(
                            "UPDATE worker_control SET intent=? WHERE attempt_id=?",
                            params![op, id],
                        )?;
                        c.execute(
                        "UPDATE lifecycle_worker_attempts SET state='pausing' WHERE attempt_id=?",
                        [id],
                    )?;
                    }
                    ("pause", "prepared")
                    | ("cancel", "prepared" | "paused" | "interrupted" | "waiting_permission") => {
                        let cancel = op == "cancel";
                        c.execute(
                            "UPDATE worker_control SET intent=NULL WHERE attempt_id=?",
                            [&id],
                        )?;
                        c.execute("UPDATE lifecycle_worker_attempts SET state=?,version=version+1,error_code=?
                               WHERE attempt_id=?",params![if cancel {"cancelled"} else {"paused"},
                                                          cancel.then_some("user_cancelled"),id])?;
                    }
                    _ => return Ok(Err(STALE)),
                }
            }
        }
    }
    c.execute(
        "INSERT INTO worker_commands VALUES(?,?,?)",
        params![mid, request, payload],
    )?;
    Ok(Ok(accepted))
}

fn absent(c: &Connection, build: &str, id: &str) -> Result<&'static str> {
    let archived = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM lifecycle_worker_attempts WHERE build_id=? AND attempt_id=?)",
        [build, id],
        |r| r.get::<_, bool>(0),
    )?;
    Ok(if archived { STALE } else { "attempt_not_found" })
}

fn current(c: &Connection, build: &str, id: &str) -> Result<Option<(String, Option<String>)>> {
    c.query_row(
        "SELECT state,intent FROM lifecycle_current_workers
        JOIN lifecycle_worker_attempts USING(attempt_id,build_id,slice_id,project_id)
        JOIN worker_control USING(attempt_id) WHERE build_id=? AND attempt_id=?",
        [build, id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

async fn list(State(s): State<Service>, path: Route<String>) -> Response {
    let Some(mid) = path.ok().and_then(|p| slices::uuid(&p.0)) else {
        return error(INVALID);
    };
    match s.write(move |c| snapshot(c, &mid)).await {
        Ok(Ok(workers)) => response(StatusCode::OK, json!({"workers":workers})),
        Ok(Err(code)) => error(code),
        Err(_) => error("store_unavailable"),
    }
}

fn snapshot(c: &Connection, mid: &str) -> Outcome<Vec<Value>> {
    if !store::mission(c, mid)? {
        return Ok(Err(MISSING));
    }
    store::reconcile(c, mid)?;
    let mut workers = Vec::new();
    if let Lookup::Found(graph) = slices::lookup(c, mid)? {
        for item in graph.slices {
            let slice = item.slice();
            let Some(a) = item.attempt else { continue };
            if let Some(mut row) = c.query_row(
                "SELECT w.state,w.permission_mode,w.error_code,p.permission_id,p.summary,k.selection_json
                 FROM lifecycle_current_workers x
                 JOIN lifecycle_worker_attempts w USING(attempt_id,build_id,slice_id,project_id)
                 JOIN worker_control k USING(attempt_id)
                 LEFT JOIN worker_permissions p ON p.attempt_id=k.attempt_id AND p.permission_id=k.permission_id
                   AND p.decision IS NULL AND w.state='waiting_permission'
                 WHERE x.attempt_id=? AND x.build_id=? AND x.slice_id=? AND x.project_id=?",
                params![a.attempt_id,graph.build_id,slice.id,slice.project_id], |r| {
                    let key = AttemptKey { attempt_id:a.attempt_id.clone(),build_id:graph.build_id.clone(),
                                           slice_id:slice.id.clone(),project_id:slice.project_id.clone() };
                    let state: WorkerState = store::parse(format!("\"{}\"",r.get::<_,String>(0)?))?;
                    let mode: PermissionMode = store::parse(format!("\"{}\"",r.get::<_,String>(1)?))?;
                    let pending = r.get::<_,Option<String>>(3)?.zip(r.get::<_,Option<String>>(4)?)
                        .map(|(id,summary)| json!({"permission_id":id,"summary":summary}));
                    let frozen = store::parse(r.get(5)?)?;
                    let selection = slices::selection_view(&frozen, slice.worker.is_some(), true);
                    Ok(json!({"attempt":key,"state":state,"permission_mode":mode,"selection":selection,
                              "error_code":r.get::<_,Option<String>>(2)?,"pending_permission":pending}))
                },
            ).optional()? {
                // Keep the live process charged to capacity. The public state
                // reports the blocking request; a pause is not yet proven.
                if let Some((id, summary)) = store::pending_action(c, &a.attempt_id)? {
                    row["state"] = json!("waiting_permission");
                    row["pending_permission"] = json!({"permission_id":id,"summary":summary});
                }
                workers.push(row);
            }
        }
    }
    Ok(Ok(workers))
}
