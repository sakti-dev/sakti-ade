use super::{
    Probe, SLOTS, Slot, index, store,
    wire::{AuthStatus, CredentialList, CredentialStatus, SaveCredential},
};
use axum::{
    Json, Router,
    body::to_bytes,
    extract::{Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
    routing::any,
};
use sha2::{Digest, Sha256};
use std::{
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::Semaphore, task::spawn_blocking, time::timeout};

#[derive(Clone, Copy)]
enum Failure {
    Invalid,
    Forbidden,
    Unknown,
    Method,
    Empty,
    Stale,
    Busy,
    Store,
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let (status, code) = match self {
            Self::Invalid => (StatusCode::BAD_REQUEST, "invalid_request"),
            Self::Forbidden => (StatusCode::FORBIDDEN, "forbidden"),
            Self::Unknown => (StatusCode::NOT_FOUND, "credential_slot_not_found"),
            Self::Method => (StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed"),
            Self::Empty => (StatusCode::CONFLICT, "credential_not_configured"),
            Self::Stale => (StatusCode::CONFLICT, "stale_credential"),
            Self::Busy => (StatusCode::CONFLICT, "check_in_progress"),
            Self::Store => (StatusCode::SERVICE_UNAVAILABLE, "store_unavailable"),
        };
        (status, Json(serde_json::json!({"code":code}))).into_response()
    }
}

type Result<T> = std::result::Result<T, Failure>;

#[derive(Default)]
struct Evidence {
    fingerprint: Option<[u8; 32]>,
    generation: u64,
    status: AuthStatus,
}

impl Evidence {
    // The digest is volatile only. Generation additionally rejects ABA when
    // a key was replaced or cleared and the original bytes were then restored.
    fn observe(&mut self, key: Option<&str>, changed: bool) -> Result<()> {
        let fingerprint = key.map(|key| <[u8; 32]>::from(Sha256::digest(key.as_bytes())));
        if changed || self.fingerprint != fingerprint {
            self.generation = self.generation.checked_add(1).ok_or(Failure::Store)?;
            self.fingerprint = fingerprint;
            self.status = AuthStatus::NotChecked;
        }
        Ok(())
    }

    fn project(&self, slot: Slot) -> CredentialStatus {
        slot.status(self.fingerprint.is_some(), self.status)
    }
}

struct Settings {
    root: PathBuf,
    bound: SocketAddr,
    state: [Mutex<Evidence>; SLOTS.len()],
    checks: [Arc<Semaphore>; SLOTS.len()],
    probe: Probe,
    limit: Duration,
}

impl Settings {
    fn read(&self, i: usize, evidence: &mut Evidence) -> Result<Option<String>> {
        let key = store::read(&self.root, SLOTS[i]).map_err(|_| Failure::Store)?;
        evidence.observe(key.as_deref(), false)?;
        Ok(key)
    }

    fn list(&self) -> Result<Json<CredentialList>> {
        let mut credentials = Vec::with_capacity(SLOTS.len());
        for (i, slot) in SLOTS.iter().copied().enumerate() {
            let mut evidence = self.state[i].lock().map_err(|_| Failure::Store)?;
            if slot.field.is_some() {
                self.read(i, &mut evidence)?;
            }
            credentials.push(evidence.project(slot));
        }
        Ok(Json(CredentialList { credentials }))
    }

    fn change(&self, i: usize, key: Option<String>) -> Result<Json<CredentialStatus>> {
        let mut evidence = self.state[i].lock().map_err(|_| Failure::Store)?;
        let changed =
            store::replace(&self.root, SLOTS[i], key.as_deref()).map_err(|_| Failure::Store)?;
        evidence.observe(key.as_deref(), changed)?;
        Ok(Json(evidence.project(SLOTS[i])))
    }

    async fn verify(self: &Arc<Self>, i: usize) -> Result<Json<CredentialStatus>> {
        // Cancellation also drops the permit, without leaving a sticky busy bit.
        let permit = self.checks[i]
            .clone()
            .try_acquire_owned()
            .map_err(|_| Failure::Busy)?;
        let start = self.clone();
        let (version, key) = blocking(move || {
            let mut evidence = start.state[i].lock().map_err(|_| Failure::Store)?;
            let key = start.read(i, &mut evidence)?.ok_or(Failure::Empty)?;
            Ok((evidence.generation, key))
        })
        .await?;

        // No lock, file descriptor or transaction remains open during I/O.
        let status = match timeout(self.limit, (self.probe)(SLOTS[i].provider, key)).await {
            Ok(Some(200..=299)) => AuthStatus::Verified,
            Ok(Some(401)) => AuthStatus::Rejected,
            _ => AuthStatus::Unavailable,
        };
        let finish = self.clone();
        blocking(move || {
            // If disconnected during the blocking final read, prevent another
            // check from overtaking this publication.
            let _permit = permit;
            let mut evidence = finish.state[i].lock().map_err(|_| Failure::Store)?;
            finish.read(i, &mut evidence)?;
            if evidence.generation != version || evidence.fingerprint.is_none() {
                return Err(Failure::Stale);
            }
            evidence.status = status;
            Ok(Json(evidence.project(SLOTS[i])))
        })
        .await
    }
}

async fn blocking<T: Send + 'static>(
    job: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    spawn_blocking(job).await.map_err(|_| Failure::Store)?
}

fn single<'a>(headers: &'a HeaderMap, name: &'static str) -> Option<&'a str> {
    let all = headers.get_all(name);
    let mut values = all.iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}

fn native(request: &Request, bound: SocketAddr) -> bool {
    let headers = request.headers();
    let authority = bound.to_string();
    bound.ip().is_loopback()
        && bound.port() != 0
        && !headers.contains_key(header::ORIGIN)
        && single(headers, "host") == Some(authority.as_str())
        && single(headers, "x-sakti-settings") == Some("1")
        && request
            .uri()
            .authority()
            .is_none_or(|a| a.as_str() == authority)
}

fn json_type(headers: &HeaderMap) -> bool {
    let Some(value) = single(headers, "content-type") else {
        return false;
    };
    let mut parts = value.split(';').map(str::trim);
    parts
        .next()
        .is_some_and(|s| s.eq_ignore_ascii_case("application/json"))
        && parts
            .next()
            .is_none_or(|s| s.eq_ignore_ascii_case("charset=utf-8"))
        && parts.next().is_none()
}

enum Target {
    List,
    Save(usize),
    Clear(usize),
    Check(usize),
}

fn resolve(request: &Request) -> Result<Target> {
    let path = request.uri().path();
    let method = request.method();
    if path == "/v1/worker-credentials" {
        return if method == Method::GET {
            Ok(Target::List)
        } else {
            Err(Failure::Method)
        };
    }
    let mut parts = path
        .strip_prefix("/v1/worker-credentials/")
        .ok_or(Failure::Unknown)?
        .split('/');
    let agent = parts.next().ok_or(Failure::Unknown)?;
    let provider = parts.next().ok_or(Failure::Unknown)?;
    let i = index(agent, provider).ok_or(Failure::Unknown)?;
    match (parts.next(), parts.next()) {
        (Some("check"), None) if method == Method::POST => Ok(Target::Check(i)),
        (None, None) if method == Method::PUT => Ok(Target::Save(i)),
        (None, None) if method == Method::DELETE => Ok(Target::Clear(i)),
        (Some("check") | None, None) => Err(Failure::Method),
        _ => Err(Failure::Unknown),
    }
}

async fn route(app: Arc<Settings>, request: Request) -> Result<Response> {
    let method = request.method();
    if (method == Method::PUT || method == Method::DELETE || method == Method::POST)
        && !native(&request, app.bound)
    {
        return Err(Failure::Forbidden);
    }
    let target = resolve(&request)?;
    if request.uri().query().is_some() {
        return Err(Failure::Invalid);
    }
    if let Target::Save(i) = target {
        if !json_type(request.headers()) || request.headers().contains_key(header::CONTENT_ENCODING)
        {
            return Err(Failure::Invalid);
        }
        // Enough for a fully unicode-escaped 4096-byte graphic ASCII value.
        let bytes = to_bytes(request.into_body(), 32 * 1024)
            .await
            .map_err(|_| Failure::Invalid)?;
        let save: SaveCredential = serde_json::from_slice(&bytes).map_err(|_| Failure::Invalid)?;
        return Ok(blocking(move || app.change(i, Some(save.api_key)))
            .await?
            .into_response());
    }
    if !to_bytes(request.into_body(), 0)
        .await
        .map_err(|_| Failure::Invalid)?
        .is_empty()
    {
        return Err(Failure::Invalid);
    }
    match target {
        Target::List => Ok(blocking(move || app.list()).await?.into_response()),
        Target::Clear(i) => Ok(blocking(move || app.change(i, None)).await?.into_response()),
        Target::Check(i) => Ok(app.verify(i).await?.into_response()),
        Target::Save(_) => Err(Failure::Invalid),
    }
}

async fn handle(State(app): State<Arc<Settings>>, request: Request) -> Response {
    let mut response = route(app, request).await.into_response();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response
}

pub(super) fn routes(root: PathBuf, bound: SocketAddr, probe: Probe, limit: Duration) -> Router {
    let app = Arc::new(Settings {
        root,
        bound,
        state: std::array::from_fn(|_| Mutex::new(Evidence::default())),
        checks: std::array::from_fn(|_| Arc::new(Semaphore::new(1))),
        probe,
        limit,
    });
    Router::new()
        .route("/v1/worker-credentials", any(handle))
        .route("/v1/worker-credentials/", any(handle))
        .route("/v1/worker-credentials/{*slot}", any(handle))
        .with_state(app)
}
