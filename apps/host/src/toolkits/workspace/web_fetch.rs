//! SSRF-safe Host `web_fetch` transport driving the sans-I/O `sakti-web-reader`
//! state machine.
//!
//! Transport rules ported from `/tmp/oh-my-pi/packages/coding-agent/src/web/{read.ts,http-session.ts}`
//! (`d2bc257862`), strengthened with explicit DNS resolution + socket pinning and
//! fail-closed private-network blocking on every request and redirect hop.

use reylo::sqlx::Connection as _;
use std::{
    io::Read,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use flate2::read::{DeflateDecoder, GzDecoder};
use reqwest::{
    Client, Method,
    header::{HeaderMap, HeaderName, HeaderValue},
    redirect::Policy,
};
use sakti_web_reader::{
    reader::{Options as ReaderOptions, Output, Reader, Request, Response, Retry, Step},
    render::{Format as RenderFormat, Options as RenderOptions},
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{sync::watch, time::Instant};
use url::Url;
use uuid::Uuid;

use super::super::codemode::{roles::capabilities, supervisor::COMMAND_SCOPE};
use super::{Result, ToolError, paths::PathPolicy};

const DEFAULT_TIMEOUT_MS: u64 = 20_000;
const MIN_TIMEOUT_MS: u64 = 1_000;
const MAX_TIMEOUT_MS: u64 = 60_000;
const DEFAULT_MAX_CHARS: usize = 65_536;
const MIN_MAX_CHARS: usize = 256;
const MAX_MAX_CHARS: usize = 200_000;
const MAX_RAW_BYTES: usize = 5 * 1024 * 1024;
const MAX_REDIRECTS: usize = 10;
const MAX_READER_STEPS: usize = 12;
const MAX_RETRY_AFTER_MS: u64 = 10_000;
const DEFAULT_RETRY_AFTER_MS: u64 = 1_000;
const MAX_TRANSIENT_DELAY_MS: u64 = 2_000;
const DEFAULT_TRANSIENT_DELAY_MS: u64 = 500;

const BODY_HEADERS: &[&str] = &[
    "content-encoding",
    "content-language",
    "content-length",
    "content-location",
    "content-type",
    "transfer-encoding",
];
const ORIGIN_HEADERS: &[&str] = &[
    "authorization",
    "cookie",
    "host",
    "proxy-authorization",
    "referer",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    url: String,
    format: Option<String>,
    max_chars: Option<u64>,
    timeout_ms: Option<u64>,
}

/// Validates that `raw` is a public HTTP(S) URL without embedded credentials.
pub(crate) fn validate_url(raw: &str, base: Option<&Url>) -> std::result::Result<Url, String> {
    let url = match base {
        Some(base) => base
            .join(raw)
            .map_err(|err| format!("Invalid URL: {err}"))?,
        None => Url::parse(raw).map_err(|err| format!("Invalid URL: {err}"))?,
    };
    if !matches!(url.scheme(), "http" | "https") {
        return Err(format!(
            "Only http:// and https:// URLs are permitted (got {}://)",
            url.scheme()
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Credentials in URLs are not permitted".into());
    }
    if url.host_str().is_none() {
        return Err("URL must include a host".into());
    }
    Ok(url)
}

/// Returns true only for globally routable unicast IPv4 addresses.
fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    let is_this_network = a == 0;
    let is_cgnat = a == 100 && (64..=127).contains(&b);
    let is_benchmark = a == 198 && (b == 18 || b == 19);
    let is_ietf_protocol = a == 192 && b == 0 && c == 0;
    let is_reserved = a >= 240;
    !(is_this_network
        || ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        || is_cgnat
        || is_benchmark
        || is_ietf_protocol
        || is_reserved)
}

/// Returns true only for globally routable unicast IPv6 addresses.
fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
        return false;
    }
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_ipv4(v4);
    }
    let seg = ip.segments();
    // Reject deprecated IPv4-compatible addresses (::a.b.c.d) as well as special ranges.
    let is_v4_compatible =
        seg[0] == 0 && seg[1] == 0 && seg[2] == 0 && seg[3] == 0 && seg[4] == 0 && seg[5] == 0;
    let is_ula = (seg[0] & 0xfe00) == 0xfc00;
    let is_link_local = (seg[0] & 0xffc0) == 0xfe80;
    let is_site_local = (seg[0] & 0xffc0) == 0xfec0;
    let is_doc = seg[0] == 0x2001 && seg[1] == 0x0db8;
    let is_discard = seg[0] == 0x0100 && seg[1] == 0 && seg[2] == 0 && seg[3] == 0;
    !(is_v4_compatible || is_ula || is_link_local || is_site_local || is_doc || is_discard)
}

pub(crate) fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

fn ip_allowed(ip: IpAddr, allow_loopback: bool) -> bool {
    is_public_ip(ip) || (allow_loopback && ip.is_loopback())
}

async fn resolve_and_pin(
    url: &Url,
    allow_loopback: bool,
) -> std::result::Result<(String, SocketAddr), String> {
    let host_raw = url.host_str().ok_or("URL missing host")?;
    let host = host_raw.trim_start_matches('[').trim_end_matches(']');
    let port = url.port_or_known_default().ok_or("URL missing port")?;

    if let Ok(ip) = host.parse::<IpAddr>() {
        if !ip_allowed(ip, allow_loopback) {
            return Err(format!("Blocked non-public IP address {ip} for web_fetch"));
        }
        return Ok((host.to_owned(), SocketAddr::new(ip, port)));
    }

    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|err| format!("DNS resolution failed for {host}: {err}"))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("DNS resolution returned no addresses for {host}"));
    }
    for addr in &addrs {
        if !ip_allowed(addr.ip(), allow_loopback) {
            return Err(format!(
                "Blocked non-public resolved address {} for host {host}",
                addr.ip()
            ));
        }
    }
    Ok((host.to_owned(), addrs[0]))
}

fn retry_after_ms(value: Option<&str>) -> Option<u64> {
    let raw = value?.trim();
    if raw.is_empty() {
        return None;
    }
    if let Ok(secs) = raw.parse::<f64>()
        && secs.is_finite()
        && secs >= 0.0
    {
        return Some((secs * 1000.0).min(u64::MAX as f64) as u64);
    }
    None
}

fn retry_delay_ms(retry: Retry, status: u16, retry_after: Option<&str>) -> Option<u64> {
    match retry {
        Retry::None => None,
        Retry::RateLimit => {
            if status == 429 {
                Some(
                    retry_after_ms(retry_after)
                        .unwrap_or(DEFAULT_RETRY_AFTER_MS)
                        .min(MAX_RETRY_AFTER_MS),
                )
            } else {
                None
            }
        }
        Retry::Transient => {
            if status != 408 && status != 429 && status < 500 {
                return None;
            }
            let hint = retry_after_ms(retry_after);
            if hint.is_some_and(|ms| ms > MAX_TRANSIENT_DELAY_MS) {
                return None;
            }
            Some(hint.unwrap_or(DEFAULT_TRANSIENT_DELAY_MS))
        }
    }
}

fn decompress_bounded(
    raw: Vec<u8>,
    content_encoding: Option<&str>,
    max_bytes: usize,
) -> std::result::Result<(Vec<u8>, bool), String> {
    let Some(enc) = content_encoding
        .map(|v| {
            v.split(',')
                .next_back()
                .unwrap_or(v)
                .trim()
                .to_ascii_lowercase()
        })
        .filter(|v| !v.is_empty() && v != "identity")
    else {
        return Ok((raw, false));
    };

    let mut out = Vec::new();
    let limit = (max_bytes as u64).saturating_add(1);
    match enc.as_str() {
        "gzip" | "x-gzip" => {
            let mut dec = GzDecoder::new(raw.as_slice()).take(limit);
            dec.read_to_end(&mut out)
                .map_err(|err| format!("Failed to decompress gzip response: {err}"))?;
        }
        "deflate" => {
            let mut dec = DeflateDecoder::new(raw.as_slice()).take(limit);
            dec.read_to_end(&mut out)
                .map_err(|err| format!("Failed to decompress deflate response: {err}"))?;
        }
        _ => return Ok((raw, false)),
    }
    let truncated = out.len() > max_bytes;
    if truncated {
        out.truncate(max_bytes);
    }
    Ok((out, truncated))
}

fn header_get<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

async fn perform_request(
    req: Request,
    deadline: Instant,
    stop: &mut watch::Receiver<bool>,
    allow_loopback: bool,
) -> std::result::Result<Response, String> {
    let mut url = validate_url(&req.url, None)?;
    let mut method = req.method.to_ascii_uppercase();
    let mut body = req.body;
    let mut headers: Vec<(String, String)> = req
        .headers
        .into_iter()
        .filter(|(k, _)| !k.eq_ignore_ascii_case("accept-encoding"))
        .collect();
    // Advertise only encodings we bound-decompress locally.
    headers.push(("Accept-Encoding".into(), "gzip, deflate".into()));

    let max_bytes = req.max_bytes.min(MAX_RAW_BYTES);
    let mut redirects = 0usize;
    let mut retried = false;

    loop {
        if *stop.borrow() {
            return Err("web_fetch cancelled".into());
        }
        let now = Instant::now();
        if now >= deadline {
            return Err("web_fetch timed out".into());
        }
        let remaining = deadline.saturating_duration_since(now);
        let (host, pinned) = resolve_and_pin(&url, allow_loopback).await?;

        let client = Client::builder()
            .redirect(Policy::none())
            .connect_timeout(remaining.min(Duration::from_secs(10)))
            .timeout(remaining)
            .resolve(&host, pinned)
            .build()
            .map_err(|err| format!("Failed to build HTTP client: {err}"))?;

        let parsed_method = Method::from_bytes(method.as_bytes())
            .map_err(|_| format!("Invalid HTTP method: {method}"))?;
        let mut req_headers = HeaderMap::new();
        for (k, v) in &headers {
            if let (Ok(name), Ok(val)) = (
                HeaderName::from_bytes(k.as_bytes()),
                HeaderValue::from_str(v),
            ) {
                req_headers.append(name, val);
            }
        }
        let mut builder = client
            .request(parsed_method, url.clone())
            .headers(req_headers);
        if let Some(payload) = &body {
            builder = builder.body(payload.clone());
        }

        let send_fut = builder.send();
        let resp = tokio::select! {
            biased;
            _ = stop.wait_for(|v| *v) => return Err("web_fetch cancelled".into()),
            _ = tokio::time::sleep_until(deadline) => return Err("web_fetch timed out".into()),
            res = send_fut => match res {
                Ok(resp) => resp,
                Err(err) => {
                    return Ok(Response {
                        status: 0,
                        url: url.to_string(),
                        headers: Vec::new(),
                        body: Vec::new(),
                        truncated: false,
                        error: Some(err.to_string()),
                    });
                }
            }
        };

        let status = resp.status().as_u16();
        let resp_headers: Vec<(String, String)> = resp
            .headers()
            .iter()
            .filter_map(|(k, v)| {
                v.to_str()
                    .ok()
                    .map(|val| (k.as_str().to_owned(), val.to_owned()))
            })
            .collect();

        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if redirects >= MAX_REDIRECTS {
                return Err("Too many HTTP redirects".into());
            }
            redirects += 1;
            let location = header_get(&resp_headers, "location")
                .ok_or_else(|| "HTTP redirect has no Location header".to_owned())?;
            let next = validate_url(location, Some(&url))?;
            if url.scheme() == "https" && next.scheme() == "http" {
                return Err("Refusing HTTPS to HTTP redirect".into());
            }
            if status == 303 || ((status == 301 || status == 302) && method == "POST") {
                body = None;
                method = "GET".into();
                headers.retain(|(k, _)| !BODY_HEADERS.iter().any(|b| k.eq_ignore_ascii_case(b)));
            } else if url.origin() != next.origin()
                && (body.is_some() || !matches!(method.as_str(), "GET" | "HEAD"))
            {
                return Err(format!(
                    "Refusing to forward {method} on a cross-origin redirect"
                ));
            }
            if url.origin() != next.origin() {
                headers.retain(|(k, _)| !ORIGIN_HEADERS.iter().any(|h| k.eq_ignore_ascii_case(h)));
            }
            url = next;
            continue;
        }

        if !retried
            && let Some(delay_ms) =
                retry_delay_ms(req.retry, status, header_get(&resp_headers, "retry-after"))
        {
            retried = true;
            let wake = Instant::now() + Duration::from_millis(delay_ms);
            if wake < deadline {
                tokio::select! {
                    biased;
                    _ = stop.wait_for(|v| *v) => return Err("web_fetch cancelled".into()),
                    _ = tokio::time::sleep_until(wake) => {}
                }
                continue;
            }
        }

        let mut raw = Vec::new();
        let mut truncated = false;
        let mut resp = resp;
        loop {
            let next_chunk = tokio::select! {
                biased;
                _ = stop.wait_for(|v| *v) => return Err("web_fetch cancelled".into()),
                _ = tokio::time::sleep_until(deadline) => return Err("web_fetch timed out".into()),
                chunk = resp.chunk() => chunk,
            };
            match next_chunk {
                Ok(Some(bytes)) => {
                    let room = max_bytes.saturating_sub(raw.len());
                    if bytes.len() > room {
                        raw.extend_from_slice(&bytes[..room]);
                        truncated = true;
                        break;
                    }
                    raw.extend_from_slice(&bytes);
                }
                Ok(None) => break,
                Err(err) => {
                    return Ok(Response {
                        status: 0,
                        url: url.to_string(),
                        headers: Vec::new(),
                        body: Vec::new(),
                        truncated: false,
                        error: Some(err.to_string()),
                    });
                }
            }
        }

        let (decoded, decomp_trunc) = decompress_bounded(
            raw,
            header_get(&resp_headers, "content-encoding"),
            max_bytes,
        )?;

        return Ok(Response {
            status,
            url: url.to_string(),
            headers: resp_headers,
            body: decoded,
            truncated: truncated || decomp_trunc,
            error: None,
        });
    }
}

pub(crate) async fn execute(
    root: &Path,
    policy: &PathPolicy,
    args: &Value,
    remaining: Duration,
    stop: watch::Receiver<bool>,
) -> Result<Value> {
    execute_inner(root, policy, args, remaining, stop, false).await
}

pub(crate) async fn execute_inner(
    root: &Path,
    policy: &PathPolicy,
    args: &Value,
    remaining: Duration,
    mut stop: watch::Receiver<bool>,
    allow_loopback: bool,
) -> Result<Value> {
    if !capabilities(policy.role).allow_web_fetch {
        return Err("web_fetch not granted".into());
    }
    let a: Args = serde_json::from_value(args.clone())
        .map_err(|_| ToolError::from("invalid web_fetch arguments"))?;
    let initial_url = validate_url(&a.url, None)?;
    let _ = resolve_and_pin(&initial_url, allow_loopback).await?;

    let format = a.format.as_deref().unwrap_or("markdown");
    let (raw_mode, render_format) = match format {
        "markdown" => (false, RenderFormat::Markdown),
        "text" => (false, RenderFormat::Text),
        "raw" => (true, RenderFormat::Markdown),
        _ => return Err("format must be 'markdown', 'text', or 'raw'".into()),
    };
    let max_chars = a
        .max_chars
        .map(|n| n as usize)
        .unwrap_or(DEFAULT_MAX_CHARS)
        .clamp(MIN_MAX_CHARS, MAX_MAX_CHARS);
    let requested_timeout = Duration::from_millis(
        a.timeout_ms
            .unwrap_or(DEFAULT_TIMEOUT_MS)
            .clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    );
    let limit = remaining.min(requested_timeout);
    if *stop.borrow() || limit.is_zero() {
        return Err("web_fetch stopped".into());
    }
    let deadline = Instant::now() + limit;
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;

    let mut reader = Reader::new(ReaderOptions {
        raw: raw_mode,
        render: RenderOptions {
            format: render_format,
            ..RenderOptions::default()
        },
        browser: false,
        sites: true,
        now_ms,
        api_user_agent: "sakti-code".into(),
        remote: Vec::new(),
        prefer_remote: false,
        ..ReaderOptions::default()
    });

    let mut step = reader.open(initial_url.as_str());
    let mut steps = 0usize;
    let output = loop {
        match step {
            Step::Done(out) => break out,
            Step::Browse { url } => {
                // Headless browser is intentionally disabled; inform the state machine cleanly.
                step = reader.resolve(Response {
                    status: 0,
                    url,
                    error: Some("browser disabled".into()),
                    ..Response::default()
                });
            }
            Step::Fetch(request) => {
                if steps >= MAX_READER_STEPS {
                    return Err("web_fetch exceeded maximum step budget".into());
                }
                steps += 1;
                let response =
                    perform_request(request, deadline, &mut stop, allow_loopback).await?;
                step = reader.resolve(response);
            }
        }
    };

    match output {
        Output::Page(page) => {
            let full = page.content;
            let char_count = full.chars().count();
            let (content, truncated, overflow_id) = if char_count > max_chars {
                let end_byte = full
                    .char_indices()
                    .nth(max_chars)
                    .map_or(full.len(), |(idx, _)| idx);
                let content = full[..end_byte].to_owned();
                let saved_id = async {
                    use crate::db::{self, codemode};
                    let scope = COMMAND_SCOPE.try_with(Clone::clone).ok()?;
                    let root = root.to_owned();
                    // Keep the receipt commit and file retention together even if the tool is cancelled.
                    tokio::spawn(async move {
                        let mut conn =
                            db::connect_sqlite(&root.join("host.sqlite3"), db::Policy::Worker)
                                .await
                                .ok()?;
                        let mut tx = conn.begin_with("BEGIN IMMEDIATE").await.ok()?;
                        let id = Uuid::new_v4().to_string();
                        let artifact = codemode::stage_overflow(
                            &mut tx,
                            &root,
                            codemode::OverflowOwner {
                                scope: scope.scope,
                                conversation_id: &scope.conversation,
                                turn_id: &scope.turn,
                                script_id: &scope.script,
                            },
                            &id,
                            full.into_bytes(),
                            db::activity::now(),
                        )
                        .await
                        .ok()?;
                        tx.commit().await.ok()?;
                        artifact.keep();
                        Some(id)
                    })
                    .await
                    .ok()
                    .flatten()
                }
                .await;
                (content, true, saved_id)
            } else {
                (full, page.truncated, None)
            };

            let mut obj = json!({
                "url": a.url,
                "final_url": page.url,
                "status": page.status,
                "content_type": page.content_type,
                "format": page.format,
                "content": content,
                "truncated": truncated,
            });
            if let Some(title) = page.title {
                obj["title"] = json!(title);
            }
            if let Some(id) = overflow_id {
                obj["overflow_id"] = json!(id);
            }
            Ok(obj)
        }
        Output::Blob { mime, url, .. } => Err(ToolError::from(format!(
            "Unsupported binary response ({mime}) at {url}"
        ))),
        Output::Failed {
            status,
            url,
            verdict,
            wall,
            notes,
        } => {
            let detail = wall.or_else(|| notes.into_iter().next()).unwrap_or(verdict);
            Err(ToolError::from(format!(
                "web_fetch failed (HTTP {status}) for {url}: {detail}"
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harnesses::toolkits::codemode::roles::CodemodeRole;
    use axum::{
        Router,
        http::{HeaderMap as AxumHeaders, StatusCode},
        response::IntoResponse,
        routing::get,
    };
    use std::net::IpAddr;

    fn test_policy(role: CodemodeRole) -> PathPolicy {
        PathPolicy {
            role,
            host_data_dir: std::env::temp_dir(),
            home_dir: None,
            projects: Vec::new(),
            other_registered_project_roots: Vec::new(),
            allowed_external_roots: None,
        }
    }

    #[test]
    fn ssrf_ip_and_url_validation_blocks_all_private_and_special_targets() {
        for blocked in [
            "127.0.0.1",
            "127.255.255.254",
            "10.0.0.1",
            "172.16.0.1",
            "172.31.255.254",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "0.0.0.1",
            "224.0.0.1",
            "198.18.0.1",
            "240.0.0.1",
            "::1",
            "::",
            "fc00::1",
            "fd12::1",
            "fe80::1",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "::ffff:10.0.0.1",
        ] {
            let ip: IpAddr = blocked.parse().unwrap();
            assert!(!is_public_ip(ip), "expected blocked IP: {blocked}");
        }
        for allowed in [
            "93.184.216.34",
            "1.1.1.1",
            "2606:2800:220:1:248:1893:25c8:1946",
        ] {
            let ip: IpAddr = allowed.parse().unwrap();
            assert!(is_public_ip(ip), "expected public IP: {allowed}");
        }
        for bad_url in [
            "file:///etc/passwd",
            "ftp://example.com/a",
            "data:text/html,hi",
            "https://user:pass@example.com/",
            "http://admin@example.com/",
            "not-a-url",
        ] {
            assert!(validate_url(bad_url, None).is_err(), "bad URL: {bad_url}");
        }
    }

    #[tokio::test]
    async fn production_execute_blocks_loopback_and_denied_roles() {
        let (_tx, stop) = watch::channel(false);
        let root = std::env::temp_dir();

        // Production path (allow_loopback = false) rejects loopback URLs.
        let err = execute(
            &root,
            &test_policy(CodemodeRole::Captain),
            &json!({"url": "http://127.0.0.1:80/"}),
            Duration::from_secs(5),
            stop.clone(),
        )
        .await
        .unwrap_err();
        assert!(err.0.to_string().contains("Blocked non-public"));

        // Verify, Assessment, and SubagentGeneral are unconditionally denied.
        for role in [
            CodemodeRole::Verify,
            CodemodeRole::Assessment,
            CodemodeRole::SubagentGeneral,
        ] {
            let err = execute(
                &root,
                &test_policy(role),
                &json!({"url": "https://example.com/"}),
                Duration::from_secs(5),
                stop.clone(),
            )
            .await
            .unwrap_err();
            assert!(err.0.to_string().contains("web_fetch not granted"));
        }
    }

    #[tokio::test]
    async fn transport_renders_markdown_text_raw_redirects_ua_retry_and_rejects_binary_or_404() {
        let app = Router::new()
            .route(
                "/article",
                get(|| async {
                    (
                        StatusCode::OK,
                        [(axum::http::header::CONTENT_TYPE, "text/html; charset=utf-8")],
                        "<!doctype html><html><head><title>Sakti Docs</title></head><body><main><h1>Hello World</h1><p>Read the <strong>manual</strong>.</p></main></body></html>",
                    )
                }),
            )
            .route(
                "/redirect",
                get(|| async {
                    (
                        StatusCode::FOUND,
                        [(axum::http::header::LOCATION, "/article")],
                        "",
                    )
                }),
            )
            .route(
                "/ua-gated",
                get(|headers: AxumHeaders| async move {
                    let ua = headers
                        .get(axum::http::header::USER_AGENT)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    if ua.starts_with("curl/") {
                        (StatusCode::FORBIDDEN, "blocked curl").into_response()
                    } else {
                        (
                            StatusCode::OK,
                            [(axum::http::header::CONTENT_TYPE, "text/plain")],
                            "allowed after ua retry",
                        )
                            .into_response()
                    }
                }),
            )
            .route(
                "/missing",
                get(|| async { (StatusCode::NOT_FOUND, "nope") }),
            )
            .route(
                "/binary",
                get(|| async {
                    (
                        StatusCode::OK,
                        [(axum::http::header::CONTENT_TYPE, "application/pdf")],
                        b"%PDF-1.4\x00\x01\x02".as_slice(),
                    )
                }),
            )
            .route(
                "/large",
                get(|| async {
                    (
                        StatusCode::OK,
                        [(axum::http::header::CONTENT_TYPE, "text/plain")],
                        "a".repeat(2000),
                    )
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let base = format!("http://{addr}");
        let root = std::env::temp_dir();
        let policy = test_policy(CodemodeRole::Captain);
        let (_tx, stop) = watch::channel(false);

        // Markdown extraction + title
        let md = execute_inner(
            &root,
            &policy,
            &json!({"url": format!("{base}/article")}),
            Duration::from_secs(10),
            stop.clone(),
            true,
        )
        .await
        .unwrap();
        assert_eq!(md["status"], 200);
        assert_eq!(md["format"], "markdown");
        assert_eq!(md["title"], "Sakti Docs");
        assert!(md["content"].as_str().unwrap().contains("Hello World"));

        // Plain text extraction
        let txt = execute_inner(
            &root,
            &policy,
            &json!({"url": format!("{base}/article"), "format": "text"}),
            Duration::from_secs(10),
            stop.clone(),
            true,
        )
        .await
        .unwrap();
        assert_eq!(txt["format"], "text");
        assert!(txt["content"].as_str().unwrap().contains("manual"));

        // Raw HTML mode
        let raw = execute_inner(
            &root,
            &policy,
            &json!({"url": format!("{base}/article"), "format": "raw"}),
            Duration::from_secs(10),
            stop.clone(),
            true,
        )
        .await
        .unwrap();
        assert_eq!(raw["format"], "raw");
        assert!(
            raw["content"]
                .as_str()
                .unwrap()
                .contains("<h1>Hello World</h1>")
        );

        // Redirect follows and updates final_url
        let redir = execute_inner(
            &root,
            &policy,
            &json!({"url": format!("{base}/redirect")}),
            Duration::from_secs(10),
            stop.clone(),
            true,
        )
        .await
        .unwrap();
        assert_eq!(redir["final_url"], format!("{base}/article"));

        // User-Agent ladder retries on 403
        let retried = execute_inner(
            &root,
            &policy,
            &json!({"url": format!("{base}/ua-gated")}),
            Duration::from_secs(10),
            stop.clone(),
            true,
        )
        .await
        .unwrap();
        assert_eq!(retried["status"], 200);
        assert!(
            retried["content"]
                .as_str()
                .unwrap()
                .contains("allowed after ua retry")
        );

        // 404 returns structured failure
        let err404 = execute_inner(
            &root,
            &policy,
            &json!({"url": format!("{base}/missing")}),
            Duration::from_secs(10),
            stop.clone(),
            true,
        )
        .await
        .unwrap_err();
        assert!(err404.0.to_string().contains("404"));

        // Binary payload returns structured failure
        let err_bin = execute_inner(
            &root,
            &policy,
            &json!({"url": format!("{base}/binary")}),
            Duration::from_secs(10),
            stop.clone(),
            true,
        )
        .await
        .unwrap_err();
        assert!(err_bin.0.to_string().contains("binary"));

        // max_chars truncation
        let trunc = execute_inner(
            &root,
            &policy,
            &json!({"url": format!("{base}/large"), "max_chars": 300}),
            Duration::from_secs(10),
            stop.clone(),
            true,
        )
        .await
        .unwrap();
        assert_eq!(trunc["truncated"], true);
        assert_eq!(trunc["content"].as_str().unwrap().chars().count(), 300);

        server.abort();
    }
}
