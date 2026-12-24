//! Host health plus the global Plan, Exploration and Project registration routes.

use axum::{
    Json, Router,
    body::{Bytes, to_bytes},
    extract::{Path, Request, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use sakti_protocol::{
    CloneProject, HEALTH_PATH, HealthResponse, PLAN_PATH, PLAN_TURNS_PATH, PROJECTS_PATH,
    PlanHttpError, PlanHttpErrorCode as Error, ProjectHttpError,
    ProjectHttpErrorCode as ProjectError, RegisterProject, SubmitPlanTurn,
};

use crate::plan::Plan;

#[path = "projects/clone.rs"]
mod project_clone;

const BODY_LIMIT: usize = 64 * 1024;
const TEXT_LIMIT: usize = 8 * 1024;

pub(crate) fn router(plan: Plan) -> Router {
    // A desktop launcher verifies the listener belongs to its own child before
    // opening the Client. Standalone Hosts omit this marker.
    let launch_id = std::env::var("SAKTI_HOST_LAUNCH_ID")
        .ok()
        .and_then(|value| HeaderValue::from_str(&value).ok());
    Router::new()
        .route(
            HEALTH_PATH,
            get(move || async move {
                let mut response = Json(HealthResponse::ready()).into_response();
                if let Some(launch) = launch_id {
                    response.headers_mut().insert("x-sakti-host-launch", launch);
                }
                response
            }),
        )
        .route(PLAN_PATH, get(snapshot).fallback(method_not_allowed))
        .route(
            "/v1/plan/permission-mode",
            get(plan_permission_mode)
                .put(set_plan_permission_mode)
                .fallback(method_not_allowed),
        )
        .route(PLAN_TURNS_PATH, post(submit).fallback(method_not_allowed))
        .route("/v1/plan/turns/{id}/stop", post(stop_plan_turn))
        .route(
            "/v1/explorations/{id}",
            get(exploration).fallback(method_not_allowed),
        )
        .route(
            PROJECTS_PATH,
            get(projects).post(register).fallback(method_not_allowed),
        )
        .route(
            "/v1/projects/clone",
            post(clone_project).fallback(method_not_allowed),
        )
        .with_state(plan)
}

async fn method_not_allowed() -> Response {
    json(
        StatusCode::METHOD_NOT_ALLOWED,
        PlanHttpError {
            code: Error::InvalidRequest,
        },
    )
}

async fn snapshot(State(plan): State<Plan>) -> Response {
    match plan.snapshot().await {
        Ok(snapshot) => json(StatusCode::OK, snapshot),
        Err(code) => error(code),
    }
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct PermissionPick {
    permission_mode: crate::lifecycle_contract::PermissionMode,
}

async fn plan_permission_mode(State(plan): State<Plan>) -> Response {
    match plan.permission_preference(None).await {
        Ok(permission_mode) => json(StatusCode::OK, PermissionPick { permission_mode }),
        Err(code) => error(code),
    }
}

async fn set_plan_permission_mode(State(plan): State<Plan>, request: Request) -> Response {
    let bytes = match read_json_body(request).await {
        Ok(bytes) => bytes,
        Err(code) => return error(code),
    };
    let Ok(pick) = serde_json::from_slice::<PermissionPick>(&bytes) else {
        return error(Error::InvalidRequest);
    };
    match plan.permission_preference(Some(pick.permission_mode)).await {
        Ok(permission_mode) => json(StatusCode::OK, PermissionPick { permission_mode }),
        Err(code) => error(code),
    }
}

async fn stop_plan_turn(
    State(plan): State<Plan>,
    Path(mut id): Path<String>,
    request: Request,
) -> Response {
    if let Err(code) = read_json_body(request).await {
        return error(code);
    }
    if !is_uuid_v4(&id) {
        return error(Error::InvalidRequest);
    }
    id.make_ascii_lowercase();
    plan.stop_turn(&id).await;
    json(
        StatusCode::ACCEPTED,
        serde_json::json!({"status": "accepted"}),
    )
}

async fn exploration(
    State(plan): State<Plan>,
    id: Result<Path<String>, axum::extract::rejection::PathRejection>,
) -> Response {
    use sakti_protocol::{ExplorationHttpError, ExplorationHttpErrorCode as Code};
    let Ok(Path(mut id)) = id else {
        return json(
            StatusCode::BAD_REQUEST,
            ExplorationHttpError {
                code: Code::InvalidRequest,
            },
        );
    };
    if !is_uuid_v4(&id) {
        return json(
            StatusCode::BAD_REQUEST,
            ExplorationHttpError {
                code: Code::InvalidRequest,
            },
        );
    }
    id.make_ascii_lowercase();
    match plan.exploration(id).await {
        Ok(Some(record)) => json(StatusCode::OK, record),
        Ok(None) => json(
            StatusCode::NOT_FOUND,
            ExplorationHttpError {
                code: Code::ExplorationNotFound,
            },
        ),
        Err(_) => json(
            StatusCode::SERVICE_UNAVAILABLE,
            ExplorationHttpError {
                code: Code::StoreUnavailable,
            },
        ),
    }
}

async fn read_json_body(request: Request) -> Result<Bytes, Error> {
    let (parts, body) = request.into_parts();
    if parts
        .headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok()?.parse::<u64>().ok())
        .is_some_and(|length| length > BODY_LIMIT as u64)
    {
        return Err(Error::RequestTooLarge);
    }
    let bytes = match to_bytes(body, BODY_LIMIT).await {
        Ok(bytes) => bytes,
        Err(err)
            if std::error::Error::source(&err)
                .is_some_and(|source| source.is::<http_body_util::LengthLimitError>()) =>
        {
            return Err(Error::RequestTooLarge);
        }
        Err(_) => return Err(Error::InvalidRequest),
    };
    let json_content_type = parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"));
    if !json_content_type {
        return Err(Error::InvalidRequest);
    }
    Ok(bytes)
}

async fn projects(State(plan): State<Plan>) -> Response {
    match plan.projects().await {
        Ok(snapshot) => json(StatusCode::OK, snapshot),
        Err(code) => project_error(code),
    }
}

async fn register(State(plan): State<Plan>, request: Request) -> Response {
    let Ok(bytes) = read_json_body(request).await else {
        return project_error(ProjectError::InvalidRequest);
    };
    let Ok(input) = serde_json::from_slice::<RegisterProject>(&bytes) else {
        return project_error(ProjectError::InvalidRequest);
    };
    match plan.register(input.path).await {
        Ok((true, project)) => json(StatusCode::CREATED, project),
        Ok((false, project)) => json(StatusCode::OK, project),
        Err(code) => project_error(code),
    }
}

async fn clone_project(State(plan): State<Plan>, request: Request) -> Response {
    let Ok(bytes) = read_json_body(request).await else {
        return project_error(ProjectError::InvalidRequest);
    };
    let Ok(input) = serde_json::from_slice::<CloneProject>(&bytes) else {
        return project_error(ProjectError::InvalidRequest);
    };
    let path = match project_clone::checkout(&input.url, &input.destination).await {
        Ok(path) => path,
        Err(code) => return project_error(code),
    };
    let Some(path) = path.to_str() else {
        return project_error(ProjectError::InvalidCheckout);
    };
    match plan.register(path.to_owned()).await {
        Ok((true, project)) => json(StatusCode::CREATED, project),
        Ok((false, project)) => json(StatusCode::OK, project),
        Err(code) => project_error(code),
    }
}

fn project_error(code: ProjectError) -> Response {
    let status = match code {
        ProjectError::InvalidRequest => StatusCode::BAD_REQUEST,
        ProjectError::DestinationExists => StatusCode::CONFLICT,
        ProjectError::CloneFailed => StatusCode::BAD_GATEWAY,
        ProjectError::InvalidCheckout => StatusCode::UNPROCESSABLE_ENTITY,
        ProjectError::StoreUnavailable => StatusCode::SERVICE_UNAVAILABLE,
    };
    json(status, ProjectHttpError { code })
}

async fn submit(State(plan): State<Plan>, request: Request) -> Response {
    let bytes = match read_json_body(request).await {
        Ok(bytes) => bytes,
        Err(code) => return error(code),
    };
    let input = match decode(bytes) {
        Ok(input) => input,
        Err(code) => return error(code),
    };
    tracing::debug!(event = "plan_turn_requested", request_id = %input.request_id);
    match plan.submit(input).await {
        Ok((true, turn)) => json(StatusCode::ACCEPTED, turn),
        Ok((false, turn)) => json(StatusCode::OK, turn),
        Err(code) => error(code),
    }
}

fn decode(bytes: Bytes) -> Result<SubmitPlanTurn, Error> {
    let mut input: SubmitPlanTurn =
        serde_json::from_slice(&bytes).map_err(|_| Error::InvalidRequest)?;
    if input.text.len() > TEXT_LIMIT {
        return Err(Error::RequestTooLarge);
    }
    if !is_uuid_v4(&input.request_id) || input.text.trim().is_empty() {
        return Err(Error::InvalidRequest);
    }
    input.request_id.make_ascii_lowercase();
    if let Some(profile) = input
        .agent_selection
        .as_mut()
        .and_then(|s| s.profile_id.as_mut())
    {
        if !is_uuid_v4(profile) {
            return Err(Error::InvalidRequest);
        }
        profile.make_ascii_lowercase();
    }
    Ok(input)
}

fn is_uuid_v4(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, &byte)| match i {
            8 | 13 | 18 | 23 => byte == b'-',
            14 => byte == b'4',
            19 => matches!(byte, b'8' | b'9' | b'a' | b'b' | b'A' | b'B'),
            _ => byte.is_ascii_hexdigit(),
        })
}

fn error(code: Error) -> Response {
    let status = match code {
        Error::InvalidRequest => StatusCode::BAD_REQUEST,
        Error::RequestTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
        Error::RequestIdConflict | Error::TurnInProgress => StatusCode::CONFLICT,
        Error::UnknownProject | Error::AgentSelectionUnavailable => {
            StatusCode::UNPROCESSABLE_ENTITY
        }
        Error::StoreUnavailable => StatusCode::SERVICE_UNAVAILABLE,
    };
    json(status, PlanHttpError { code })
}

fn json(status: StatusCode, value: impl serde::Serialize) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}
