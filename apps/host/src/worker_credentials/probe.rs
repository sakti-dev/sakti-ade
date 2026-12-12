//! Explicit opt-in verification only. The adapter does not send prompts and
//! never reads, logs or forwards provider response bodies or error strings.
use super::Probe;
use reqwest::{
    Client, Request,
    header::{AUTHORIZATION, HeaderName, HeaderValue},
    redirect::Policy,
};
use std::{sync::Arc, time::Duration};

pub(super) const TIMEOUT: Duration = Duration::from_secs(8);

fn request(client: &Client, provider: &str, key: &str) -> Option<Request> {
    let (url, name, mut value) = match provider {
        "openai" | "mistral" | "openrouter" => {
            let endpoint = match provider {
                "openai" => "https://api.openai.com/v1/models",
                "mistral" => "https://api.mistral.ai/v1/models",
                _ => "https://openrouter.ai/api/v1/key",
            };
            (
                endpoint,
                AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {key}")).ok()?,
            )
        }
        "anthropic" => (
            "https://api.anthropic.com/v1/models",
            HeaderName::from_static("x-api-key"),
            HeaderValue::from_str(key).ok()?,
        ),
        "google" => (
            "https://generativelanguage.googleapis.com/v1beta/models",
            HeaderName::from_static("x-goog-api-key"),
            HeaderValue::from_str(key).ok()?,
        ),
        _ => return None,
    };
    value.set_sensitive(true);
    let mut req = client.get(url).header(name, value);
    if provider == "anthropic" {
        req = req.header("anthropic-version", "2023-06-01");
    }
    req.build().ok()
}

pub(super) fn provider() -> Probe {
    Arc::new(|provider, key| {
        Box::pin(async move {
            let client = Client::builder()
                .https_only(true)
                .no_proxy()
                .redirect(Policy::none())
                .retry(reqwest::retry::never())
                .timeout(TIMEOUT)
                .build()
                .ok()?;
            let req = request(&client, provider, &key)?;
            Some(client.execute(req).await.ok()?.status().as_u16())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn requests_have_fixed_destinations_and_sensitive_headers_without_sending() {
        let client = Client::builder().no_proxy().build().unwrap();
        for (provider, url, header) in [
            (
                "openai",
                "https://api.openai.com/v1/models",
                "authorization",
            ),
            (
                "mistral",
                "https://api.mistral.ai/v1/models",
                "authorization",
            ),
            (
                "openrouter",
                "https://openrouter.ai/api/v1/key",
                "authorization",
            ),
            (
                "anthropic",
                "https://api.anthropic.com/v1/models",
                "x-api-key",
            ),
            (
                "google",
                "https://generativelanguage.googleapis.com/v1beta/models",
                "x-goog-api-key",
            ),
        ] {
            let req = request(&client, provider, "DUMMY_ONLY").unwrap();
            assert_eq!(req.url().as_str(), url);
            assert_eq!(req.method(), reqwest::Method::GET);
            assert!(req.body().is_none());
            let auth = &req.headers()[header];
            assert!(auth.is_sensitive());
            assert_eq!(
                auth,
                if header == "authorization" {
                    "Bearer DUMMY_ONLY"
                } else {
                    "DUMMY_ONLY"
                }
            );
            if provider == "anthropic" {
                assert_eq!(req.headers()["anthropic-version"], "2023-06-01");
            }
            assert!(!format!("{req:?}").contains("DUMMY_ONLY"));
        }
        assert!(request(&client, "https://example.invalid", "DUMMY_ONLY").is_none());
    }
}
