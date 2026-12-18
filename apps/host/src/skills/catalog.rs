use std::{process::Stdio, sync::Arc, time::Duration};

use axum::{
    Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{io::AsyncWriteExt, process::Command, sync::Mutex, time::Instant};

use super::{Error, installer::valid_repository, reply};

const ORIGIN: &str = "https://sakti-skills-api.vercel.app";
const MAX_BODY: usize = 512 * 1024;
const ENROLLMENT_RETRY: Duration = Duration::from_secs(60);
const ATTRIBUTES: [&str; 4] = ["service", "sakti-skills", "origin", ORIGIN];

#[derive(Clone)]
struct Catalog {
    client: Option<reqwest::Client>,
    installation: Arc<Mutex<Installation>>,
}

#[derive(Default)]
struct Installation {
    loaded: bool,
    token: Option<String>,
    retry_at: Option<Instant>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    #[serde(default)]
    page: u16,
    q: Option<String>,
}

pub(super) fn router() -> Router {
    Router::new()
        .route("/v1/skills/catalog", get(skills))
        .route("/v1/skills/catalog/sources", get(sources))
        .route("/v1/skills/catalog/sources/{owner}/{repo}", get(source))
        .with_state(Catalog {
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(18))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .ok(),
            installation: Default::default(),
        })
}

async fn skills(State(catalog): State<Catalog>, Query(page): Query<Page>) -> Response {
    if page.q.is_some() && page.page != 0 {
        return Error::InvalidRequest.into_response();
    }
    catalog.get("/v1/skills", page).await
}

async fn sources(State(catalog): State<Catalog>, Query(page): Query<Page>) -> Response {
    catalog.get("/v1/skill-sources", page).await
}

async fn source(
    State(catalog): State<Catalog>,
    Path((owner, repo)): Path<(String, String)>,
    Query(page): Query<Page>,
) -> Response {
    if !valid_repository(&owner, &repo) || page.q.is_some() {
        return Error::InvalidRequest.into_response();
    }
    catalog
        .get(&format!("/v1/skill-sources/{owner}/{repo}"), page)
        .await
}

impl Catalog {
    async fn get(&self, path: &str, page: Page) -> Response {
        let query = page.q.as_deref().map(str::trim);
        if page.page > 3999 || query.is_some_and(|q| !(2..=128).contains(&q.len())) {
            return Error::InvalidRequest.into_response();
        }
        let Some(client) = &self.client else {
            return unavailable();
        };
        let Ok(mut url) = reqwest::Url::parse(&format!("{ORIGIN}{path}")) else {
            return unavailable();
        };
        url.query_pairs_mut()
            .append_pair("page", &page.page.to_string());
        if let Some(q) = query {
            url.query_pairs_mut().append_pair("q", q);
        }
        let token = match self.token(client).await {
            Ok(token) => token,
            Err(response) => return *response,
        };
        let Ok(response) = client.get(url).bearer_auth(&token).send().await else {
            return unavailable();
        };
        match response.status() {
            StatusCode::OK => match body(response).await {
                Some(value) => reply(StatusCode::OK, value),
                None => unavailable(),
            },
            StatusCode::TOO_MANY_REQUESTS => limited(response.headers()),
            StatusCode::UNAUTHORIZED => {
                let mut installation = self.installation.lock().await;
                if installation.token.as_deref() == Some(&token) {
                    installation.token = None;
                    installation.retry_at = None;
                    clear_secret().await;
                }
                unavailable()
            }
            _ => unavailable(),
        }
    }

    async fn token(&self, client: &reqwest::Client) -> Result<String, Box<Response>> {
        let mut installation = self.installation.lock().await;
        if !installation.loaded {
            installation.token = lookup_secret().await;
            installation.loaded = true;
        }
        if let Some(token) = &installation.token {
            return Ok(token.clone());
        }
        if installation.retry_at.is_some_and(|at| Instant::now() < at) {
            return Err(Box::new(unavailable()));
        }
        installation.retry_at = Some(Instant::now() + ENROLLMENT_RETRY);
        let response = client
            .post(format!("{ORIGIN}/v1/installations"))
            .send()
            .await
            .map_err(|_| Box::new(unavailable()))?;
        if response.status() == StatusCode::TOO_MANY_REQUESTS {
            return Err(Box::new(limited(response.headers())));
        }
        if response.status() != StatusCode::CREATED {
            return Err(Box::new(unavailable()));
        }
        let token = body(response)
            .await
            .and_then(|value| {
                value
                    .get("token")
                    .and_then(Value::as_str)
                    .filter(|token| valid_token(token))
                    .map(str::to_owned)
            })
            .ok_or_else(|| Box::new(unavailable()))?;
        save_secret(&token).await;
        installation.token = Some(token.clone());
        Ok(token)
    }
}

async fn body(mut response: reqwest::Response) -> Option<Value> {
    if response
        .content_length()
        .is_some_and(|bytes| bytes > MAX_BODY as u64)
    {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if bytes.len() + chunk.len() > MAX_BODY {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).ok()
}

fn valid_token(token: &str) -> bool {
    token.strip_prefix("sakti_install_").is_some_and(|value| {
        value.len() == 43
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
    })
}

fn limited(headers: &HeaderMap) -> Response {
    let retry = headers
        .get(header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(60);
    reply(
        StatusCode::TOO_MANY_REQUESTS,
        json!({ "code": "catalog_rate_limited", "retryAfterSeconds": retry }),
    )
}

fn unavailable() -> Response {
    reply(
        StatusCode::SERVICE_UNAVAILABLE,
        json!({ "code": "catalog_unavailable" }),
    )
}

fn secret_tool() -> Command {
    let mut command = Command::new("secret-tool");
    command.kill_on_drop(true).stderr(Stdio::null());
    command
}

async fn lookup_secret() -> Option<String> {
    let output = tokio::time::timeout(
        Duration::from_secs(2),
        secret_tool()
            .arg("lookup")
            .args(ATTRIBUTES)
            .stdin(Stdio::null())
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    let value = std::str::from_utf8(&output.stdout).ok()?.trim();
    (output.status.success() && valid_token(value)).then(|| value.to_owned())
}

async fn save_secret(token: &str) {
    let operation = async {
        let mut child = secret_tool()
            .args(["store", "--label=Sakti Skills Catalog"])
            .args(ATTRIBUTES)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(token.as_bytes()).await?;
        }
        child.wait().await
    };
    if !matches!(tokio::time::timeout(Duration::from_secs(2), operation).await, Ok(Ok(status)) if status.success())
    {
        tracing::debug!(
            event = "skills_credential_store_unavailable",
            "Catalog credential kept in memory"
        );
    }
}

async fn clear_secret() {
    let _ = tokio::time::timeout(
        Duration::from_secs(2),
        secret_tool()
            .arg("clear")
            .args(ATTRIBUTES)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .status(),
    )
    .await;
}
