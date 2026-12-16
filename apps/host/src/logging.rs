use std::{io, time::Instant};

use axum::{
    extract::{MatchedPath, Request},
    http::Method,
    middleware::Next,
    response::Response,
};
use tracing::Instrument;
use tracing_subscriber::{EnvFilter, filter::LevelFilter};
use uuid::Uuid;

pub(crate) fn init() {
    let filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .from_env_lossy();
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(filter)
        .with_writer(io::stderr)
        .init();
}

pub(crate) async fn http(request: Request, next: Next) -> Response {
    let http_request_id = Uuid::new_v4();
    let method = match *request.method() {
        Method::GET => "GET",
        Method::HEAD => "HEAD",
        Method::POST => "POST",
        Method::PUT => "PUT",
        Method::PATCH => "PATCH",
        Method::DELETE => "DELETE",
        Method::OPTIONS => "OPTIONS",
        _ => "OTHER",
    };
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map_or_else(|| "unmatched".to_owned(), |route| route.as_str().to_owned());
    let span = tracing::info_span!("host_http", %http_request_id, method, route);
    let started = Instant::now();
    async move {
        tracing::debug!(event = "http_request_started");
        let response = next.run(request).await;
        let status = response.status().as_u16();
        let elapsed_ms = started.elapsed().as_secs_f64() * 1_000.0;
        // Keep request fields available even when a filter drops the INFO span.
        macro_rules! finished {
            ($level:expr) => {
                tracing::event!($level, event = "http_request_finished", %http_request_id,
                    method, %route, status, elapsed_ms)
            };
        }
        match status {
            500..=599 => finished!(tracing::Level::ERROR),
            401 | 403 => finished!(tracing::Level::WARN),
            400..=499 if !matches!(method, "GET" | "HEAD") => {
                finished!(tracing::Level::WARN)
            }
            _ if matches!(method, "GET" | "HEAD") => {
                finished!(tracing::Level::DEBUG)
            }
            _ => finished!(tracing::Level::INFO),
        }
        response
    }
    .instrument(span)
    .await
}
