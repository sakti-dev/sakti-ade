use axum::{
    Json, Router,
    body::to_bytes,
    extract::{Path, Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use reylo::sqlx::Connection as _;
use sakti_protocol::{
    AGENT_PREFERENCES_PATH, AGENT_PROFILES_PATH, AGENT_ROLE_CAPABILITIES_PATH, AGENTS_PATH,
    AgentDescriptor, CreateAgentProfile, RecordAgentSelection, UpdateAgentPreferences,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use super::{Agents, Fault, Outcome, model_preferences, store, validation};

const BODY_LIMIT: usize = 64 * 1024;

pub(crate) fn router(service: Agents) -> Router {
    Router::new()
        .route(AGENTS_PATH, get(catalog).fallback(wrong_method))
        .route(
            "/v1/agents/{id}/model-preferences",
            get(model_preferences_get)
                .put(model_preferences_put)
                .fallback(wrong_method),
        )
        .route(
            AGENT_ROLE_CAPABILITIES_PATH,
            get(roles).fallback(wrong_method),
        )
        .route(
            AGENT_PROFILES_PATH,
            get(profiles).post(create).fallback(wrong_method),
        )
        .route(
            AGENT_PREFERENCES_PATH,
            get(preferences).put(update).fallback(wrong_method),
        )
        .route(
            "/v1/agent-preferences/selections",
            post(select).fallback(wrong_method),
        )
        .with_state(service)
}

fn response(status: StatusCode, body: impl Serialize) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

async fn wrong_method() -> Response {
    response(
        StatusCode::METHOD_NOT_ALLOWED,
        json!({ "code": Fault::Invalid.code() }),
    )
}

impl IntoResponse for Fault {
    fn into_response(self) -> Response {
        let status = match self {
            Self::Invalid => StatusCode::BAD_REQUEST,
            Self::Conflict | Self::Stale | Self::ProfileLimit | Self::Exhausted => {
                StatusCode::CONFLICT
            }
            Self::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::Unknown | Self::Unavailable | Self::Unsupported | Self::ProfileMismatch => {
                StatusCode::UNPROCESSABLE_ENTITY
            }
            Self::Store => StatusCode::SERVICE_UNAVAILABLE,
        };
        response(status, json!({ "code": self.code() }))
    }
}

async fn body<T: Serialize + DeserializeOwned>(request: Request) -> Outcome<T> {
    let (parts, body) = request.into_parts();
    if parts
        .headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
        .is_some_and(|n| n > BODY_LIMIT as u64)
    {
        return Err(Fault::TooLarge);
    }
    let bytes = to_bytes(body, BODY_LIMIT).await.map_err(|e| {
        if std::error::Error::source(&e).is_some_and(|s| s.is::<http_body_util::LengthLimitError>())
        {
            Fault::TooLarge
        } else {
            Fault::Invalid
        }
    })?;
    if !parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(';').next())
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("application/json"))
    {
        return Err(Fault::Invalid);
    }
    let input: T = serde_json::from_slice(&bytes).map_err(|_| Fault::Invalid)?;
    // Serde's Option fields alone accept missing keys. Require the exact wire
    // shape, including null model/profile/default, and reject unadvertised fields.
    let raw: Value = serde_json::from_slice(&bytes).map_err(|_| Fault::Invalid)?;
    if serde_json::to_value(&input).map_err(|_| Fault::Invalid)? != raw {
        return Err(Fault::Invalid);
    }
    Ok(input)
}

async fn catalog(State(service): State<Agents>) -> Outcome<Response> {
    let catalog = service.catalog().await.map_err(|_| Fault::Store)?;
    Ok(response(StatusCode::OK, catalog))
}

async fn model_preference_agent(service: &Agents, id: String) -> Outcome<AgentDescriptor> {
    service
        .0
        .discovery
        .catalog()
        .await?
        .agents
        .into_iter()
        .find(|agent| agent.agent_id == id)
        .ok_or(Fault::Unknown)
}

async fn model_preferences_get(
    State(service): State<Agents>,
    Path(id): Path<String>,
) -> Outcome<Response> {
    validation::agent_id(&id)?;
    let mut db = service.connect().await?;
    let agent = model_preference_agent(&service, id).await?;
    let prefs = model_preferences::get(&mut db, &agent.agent_id).await?;
    Ok(response(StatusCode::OK, prefs))
}

async fn model_preferences_put(
    State(service): State<Agents>,
    Path(id): Path<String>,
    request: Request,
) -> Outcome<Response> {
    validation::agent_id(&id)?;
    let input = body(request).await?;
    let mut db = service.connect().await?;
    let agent = model_preference_agent(&service, id).await?;
    let prefs = model_preferences::save(&mut db, &agent, input).await?;
    Ok(response(StatusCode::OK, prefs))
}

async fn roles(State(service): State<Agents>) -> Outcome<Response> {
    let mut db = service.connect().await?;
    let mut tx = db.begin().await?;
    let capabilities = store::role_capabilities(&mut tx, &service.0.discovery).await?;
    tx.commit().await?;
    Ok(response(StatusCode::OK, capabilities))
}

async fn profiles(State(service): State<Agents>) -> Outcome<Response> {
    let mut db = service.connect().await?;
    let profiles = store::profiles(&mut db).await?;
    Ok(response(StatusCode::OK, profiles))
}

async fn create(State(service): State<Agents>, request: Request) -> Outcome<Response> {
    let input: CreateAgentProfile = body(request).await?;
    let mut db = service.connect().await?;
    let (new, profile) = store::create(&mut db, &service.0.discovery, input).await?;
    Ok(response(
        if new {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        profile,
    ))
}

async fn preferences(State(service): State<Agents>) -> Outcome<Response> {
    let result = service.preferences().await.map_err(|_| Fault::Store)?;
    Ok(response(StatusCode::OK, result))
}

async fn update(State(service): State<Agents>, request: Request) -> Outcome<Response> {
    let input: UpdateAgentPreferences = body(request).await?;
    let mut db = service.connect().await?;
    let result = store::update(&mut db, &service.0.discovery, input).await?;
    Ok(response(StatusCode::OK, result))
}

async fn select(State(service): State<Agents>, request: Request) -> Outcome<Response> {
    let input: RecordAgentSelection = body(request).await?;
    let mut db = service.connect().await?;
    let result = store::select(&mut db, &service.0.discovery, input).await?;
    Ok(response(StatusCode::OK, result))
}
