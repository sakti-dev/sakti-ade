use axum::{ServiceExt, body::Body, http::Request};
use serde_json::json;
use std::{future::poll_fn, path::Path};

async fn save<S: ServiceExt<Request<Body>>>(
    mut service: S,
    path: &str,
    value: &str,
) -> Result<S::Response, S::Error> {
    let request = Request::put(path)
        .header("host", "127.0.0.1:48763")
        .header("x-sakti-settings", "1")
        .header("content-type", "application/json")
        .body(Body::from(json!({"api_key": value}).to_string()))
        .unwrap();
    poll_fn(|cx| service.poll_ready(cx)).await?;
    service.call(request).await
}

pub(super) async fn provision(root: &Path, slot: &str, value: &str) {
    let app =
        crate::worker_credentials::router(root.to_owned(), "127.0.0.1:48763".parse().unwrap());
    let result = save(app, &format!("/v1/worker-credentials/{slot}"), value)
        .await
        .unwrap();
    assert_eq!(result.status(), 200);
}
