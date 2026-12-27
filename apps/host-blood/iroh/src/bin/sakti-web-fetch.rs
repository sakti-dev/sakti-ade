use std::{
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::Result;
use flate2::read::{DeflateDecoder, GzDecoder};
use reqwest::{
    Client, Method,
    header::{HeaderMap, HeaderName, HeaderValue},
    redirect::Policy,
};
use sakti_web_reader::{
    reader::{Options as ReaderOptions, Output, Page, Reader, Request, Response, Retry, Step},
    render::{Format as RenderFormat, Options as RenderOptions},
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::time::Instant;
use url::Url;

const MAX_REQUEST_BYTES: u64 = 65_536;
const MAX_TIMEOUT_MS: u64 = 60_000;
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

fn read_request(input: impl Read) -> Option<Value> {
    let mut bytes = Vec::new();
    input
        .take(MAX_REQUEST_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_REQUEST_BYTES {
        return None;
    }
    let request: Value = serde_json::from_slice(&bytes).ok()?;
    request.is_object().then_some(request)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestArgs {
    url: String,
    format: String,
    timeout_ms: u64,
}

#[derive(Clone, Copy)]
enum FetchFormat {
    Markdown,
    Text,
    Raw,
}

impl FetchFormat {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "markdown" => Some(Self::Markdown),
            "text" => Some(Self::Text),
            "raw" => Some(Self::Raw),
            _ => None,
        }
    }

    const fn is_raw(self) -> bool {
        matches!(self, Self::Raw)
    }

    const fn render_format(self) -> RenderFormat {
        match self {
            Self::Markdown | Self::Raw => RenderFormat::Markdown,
            Self::Text => RenderFormat::Text,
        }
    }
}

struct ParsedRequest {
    initial_url: Url,
    format: FetchFormat,
    timeout_ms: u64,
}

#[derive(Debug)]
struct Failure {
    code: &'static str,
    message: String,
}

impl Failure {
    fn unavailable(message: impl Into<String>) -> Self {
        Self {
            code: "unavailable",
            message: message.into(),
        }
    }

    fn timed_out(message: impl Into<String>) -> Self {
        Self {
            code: "timed_out",
            message: message.into(),
        }
    }
}

fn failure_reply(code: &'static str, message: impl Into<String>) -> Value {
    json!({"ok": false, "code": code, "message": message.into()})
}

fn success_reply(page: Page) -> Value {
    let mut page_obj = json!({
        "final_url": page.url,
        "status": page.status,
        "content_type": page.content_type,
        "format": page.format,
        "content": page.content,
        "truncated": page.truncated,
    });
    if let Some(title) = page.title {
        page_obj["title"] = json!(title);
    }
    json!({"ok": true, "page": page_obj})
}

fn parse_request(request: Value) -> std::result::Result<ParsedRequest, String> {
    let args: RequestArgs =
        serde_json::from_value(request).map_err(|_| "Invalid web reader request".to_owned())?;
    let format = FetchFormat::parse(&args.format)
        .ok_or_else(|| "format must be 'markdown', 'text', or 'raw'".to_owned())?;
    if args.timeout_ms == 0 || args.timeout_ms > MAX_TIMEOUT_MS {
        return Err(format!("timeout_ms must be between 1 and {MAX_TIMEOUT_MS}"));
    }
    let initial_url = validate_url(&args.url, None)?;
    Ok(ParsedRequest {
        initial_url,
        format,
        timeout_ms: args.timeout_ms,
    })
}

/// Validates that `raw` is a public HTTP(S) URL without embedded credentials.
fn validate_url(raw: &str, base: Option<&Url>) -> std::result::Result<Url, String> {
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

fn is_public_ip(ip: IpAddr) -> bool {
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
    allow_loopback: bool,
) -> std::result::Result<Response, Failure> {
    let mut url = validate_url(&req.url, None).map_err(Failure::unavailable)?;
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
        let now = Instant::now();
        if now >= deadline {
            return Err(Failure::timed_out("web_fetch timed out"));
        }
        let (host, pinned) = tokio::select! {
            biased;
            _ = tokio::time::sleep_until(deadline) => {
                return Err(Failure::timed_out("web_fetch timed out"));
            }
            result = resolve_and_pin(&url, allow_loopback) => {
                result.map_err(Failure::unavailable)?
            }
        };

        let remaining = deadline.saturating_duration_since(Instant::now());
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .connect_timeout(remaining.min(Duration::from_secs(10)))
            .timeout(remaining)
            .resolve(&host, pinned)
            .build()
            .map_err(|err| Failure::unavailable(format!("Failed to build HTTP client: {err}")))?;

        let parsed_method = Method::from_bytes(method.as_bytes())
            .map_err(|_| Failure::unavailable(format!("Invalid HTTP method: {method}")))?;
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
            _ = tokio::time::sleep_until(deadline) => {
                return Err(Failure::timed_out("web_fetch timed out"));
            }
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
                return Err(Failure::unavailable("Too many HTTP redirects"));
            }
            redirects += 1;
            let location = header_get(&resp_headers, "location")
                .ok_or_else(|| Failure::unavailable("HTTP redirect has no Location header"))?;
            let next = validate_url(location, Some(&url)).map_err(Failure::unavailable)?;
            if url.scheme() == "https" && next.scheme() == "http" {
                return Err(Failure::unavailable("Refusing HTTPS to HTTP redirect"));
            }
            if status == 303 || ((status == 301 || status == 302) && method == "POST") {
                body = None;
                method = "GET".into();
                headers.retain(|(k, _)| !BODY_HEADERS.iter().any(|b| k.eq_ignore_ascii_case(b)));
            } else if url.origin() != next.origin()
                && (body.is_some() || !matches!(method.as_str(), "GET" | "HEAD"))
            {
                return Err(Failure::unavailable(format!(
                    "Refusing to forward {method} on a cross-origin redirect"
                )));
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
                tokio::time::sleep_until(wake).await;
                continue;
            }
        }

        let mut raw = Vec::new();
        let mut truncated = false;
        let mut resp = resp;
        loop {
            let next_chunk = tokio::select! {
                biased;
                _ = tokio::time::sleep_until(deadline) => {
                    return Err(Failure::timed_out("web_fetch timed out"));
                }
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
        )
        .map_err(Failure::unavailable)?;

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

async fn read_page(
    request: ParsedRequest,
    allow_loopback: bool,
) -> std::result::Result<Page, Failure> {
    let deadline = Instant::now() + Duration::from_millis(request.timeout_ms);
    tokio::select! {
        biased;
        _ = tokio::time::sleep_until(deadline) => {
            return Err(Failure::timed_out("web_fetch timed out"));
        }
        result = resolve_and_pin(&request.initial_url, allow_loopback) => {
            result.map_err(Failure::unavailable)?;
        }
    }

    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;

    let mut reader = Reader::new(ReaderOptions {
        raw: request.format.is_raw(),
        render: RenderOptions {
            format: request.format.render_format(),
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

    let mut step = reader.open(request.initial_url.as_str());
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
            Step::Fetch(fetch) => {
                if steps >= MAX_READER_STEPS {
                    return Err(Failure::unavailable(
                        "web_fetch exceeded maximum step budget",
                    ));
                }
                steps += 1;
                let response = perform_request(fetch, deadline, allow_loopback).await?;
                step = reader.resolve(response);
            }
        }
    };

    match output {
        Output::Page(page) => Ok(page),
        Output::Blob { mime, url, .. } => Err(Failure::unavailable(format!(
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
            Err(Failure::unavailable(format!(
                "web_fetch failed (HTTP {status}) for {url}: {detail}"
            )))
        }
    }
}

async fn execute(request: ParsedRequest, allow_loopback: bool) -> Value {
    match read_page(request, allow_loopback).await {
        Ok(page) => success_reply(page),
        Err(failure) => failure_reply(failure.code, failure.message),
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let reply = match read_request(io::stdin().lock()) {
        None => failure_reply("invalid_request", "Invalid web reader request"),
        Some(request) => match parse_request(request) {
            Err(message) => failure_reply("invalid_request", message),
            Ok(request) => execute(request, false).await,
        },
    };
    let mut output = io::stdout().lock();
    serde_json::to_writer(&mut output, &reply)?;
    output.write_all(b"\n")?;
    output.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{
        Compression,
        write::{DeflateEncoder, GzEncoder},
    };
    use std::{
        io::Write,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    struct TestResponse {
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        delay_ms: u64,
    }

    impl TestResponse {
        fn text(status: u16, content_type: &str, body: impl AsRef<[u8]>) -> Self {
            Self {
                status,
                headers: vec![("Content-Type".into(), content_type.into())],
                body: body.as_ref().to_vec(),
                delay_ms: 0,
            }
        }

        fn header(mut self, name: &str, value: &str) -> Self {
            self.headers.push((name.into(), value.into()));
            self
        }

        fn delayed(mut self, delay_ms: u64) -> Self {
            self.delay_ms = delay_ms;
            self
        }
    }

    type TestHandler =
        Arc<dyn Fn(&str, &str, &[(String, String)], usize) -> TestResponse + Send + Sync>;

    async fn spawn_server(handler: TestHandler) -> (SocketAddr, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let count = Arc::new(AtomicUsize::new(0));
        let handle = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let handler = handler.clone();
                let attempt = count.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    let mut data = Vec::new();
                    let mut buf = [0u8; 4096];
                    let header_end = loop {
                        match stream.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => {
                                data.extend_from_slice(&buf[..n]);
                                if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                                    break pos;
                                }
                                if data.len() > 65_536 {
                                    return;
                                }
                            }
                        }
                    };
                    let head = String::from_utf8_lossy(&data[..header_end]);
                    let mut lines = head.split("\r\n");
                    let mut parts = lines.next().unwrap_or_default().split_whitespace();
                    let method = parts.next().unwrap_or_default().to_owned();
                    let path = parts.next().unwrap_or_default().to_owned();
                    let mut headers = Vec::new();
                    for line in lines {
                        if let Some((name, value)) = line.split_once(':') {
                            headers
                                .push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
                        }
                    }
                    let response = handler(&method, &path, &headers, attempt);
                    if response.delay_ms > 0 {
                        tokio::time::sleep(Duration::from_millis(response.delay_ms)).await;
                    }
                    let reason = match response.status {
                        200 => "OK",
                        301 => "Moved Permanently",
                        302 => "Found",
                        303 => "See Other",
                        403 => "Forbidden",
                        404 => "Not Found",
                        429 => "Too Many Requests",
                        500 => "Internal Server Error",
                        503 => "Service Unavailable",
                        _ => "Status",
                    };
                    let mut head = format!("HTTP/1.1 {} {}\r\n", response.status, reason);
                    for (name, value) in &response.headers {
                        head.push_str(&format!("{name}: {value}\r\n"));
                    }
                    head.push_str(&format!(
                        "Content-Length: {}\r\nConnection: close\r\n\r\n",
                        response.body.len()
                    ));
                    let _ = stream.write_all(head.as_bytes()).await;
                    let _ = stream.write_all(&response.body).await;
                    let _ = stream.flush().await;
                });
            }
        });
        (addr, handle)
    }

    async fn fetch_reply(url: String, format: &str, timeout_ms: u64) -> Value {
        let parsed = parse_request(json!({
            "url": url,
            "format": format,
            "timeout_ms": timeout_ms,
        }))
        .unwrap();
        execute(parsed, true).await
    }

    #[test]
    fn read_request_is_bounded_and_single_frame() {
        assert!(read_request(r#"{"url":"https://example.com/"}"#.as_bytes()).is_some());
        assert!(read_request(b"[]".as_slice()).is_none());
        assert!(read_request(b"{}".as_slice()).is_some());
        assert!(read_request(b"{}{}".as_slice()).is_none());
        assert!(read_request(b"".as_slice()).is_none());
        assert!(read_request(b"{\"url\":\"https://example.com/\"}\n".as_slice()).is_some());
        let too_long = format!("{{\"url\":\"{}\"}}", "a".repeat(MAX_REQUEST_BYTES as usize));
        assert!(read_request(too_long.as_bytes()).is_none());
    }

    #[test]
    fn request_validation_is_strict() {
        assert!(
            parse_request(json!({
                "url": "https://example.com/",
                "format": "markdown",
                "timeout_ms": 50,
            }))
            .is_ok()
        );
        for bad in [
            json!({"url": "https://example.com/", "format": "markdown"}),
            json!({"url": "https://example.com/", "format": "markdown", "timeout_ms": 50, "browser": true}),
            json!({"url": "https://example.com/", "format": "markdown", "timeout_ms": 50, "allow_loopback": true}),
            json!({"url": "https://example.com/", "format": "html", "timeout_ms": 50}),
            json!({"url": "https://example.com/", "format": "markdown", "timeout_ms": "50"}),
            json!({"url": "https://example.com/", "format": "markdown", "timeout_ms": 1.5}),
            json!({"url": "https://example.com/", "format": "markdown", "timeout_ms": 0}),
            json!({"url": "https://example.com/", "format": "markdown", "timeout_ms": 60_001}),
            json!({"url": "ftp://example.com/", "format": "markdown", "timeout_ms": 50}),
            json!({"url": "https://user:pass@example.com/", "format": "markdown", "timeout_ms": 50}),
            json!({"url": "not-a-url", "format": "markdown", "timeout_ms": 50}),
        ] {
            assert!(
                parse_request(bad.clone()).is_err(),
                "expected invalid: {bad}"
            );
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
    async fn production_blocks_loopback_without_an_override() {
        let parsed = parse_request(json!({
            "url": "http://127.0.0.1:9/",
            "format": "markdown",
            "timeout_ms": 100,
        }))
        .unwrap();
        let reply = execute(parsed, false).await;
        assert_eq!(reply["ok"], false);
        assert_eq!(reply["code"], "unavailable");
        assert!(
            reply["message"]
                .as_str()
                .unwrap()
                .contains("Blocked non-public")
        );
    }

    #[tokio::test]
    async fn transport_renders_formats_redirects_retries_and_failures() {
        let handler: TestHandler = Arc::new(
            |method: &str, path: &str, headers: &[(String, String)], _attempt: usize| match path {
                "/article" => TestResponse::text(
                    200,
                    "text/html; charset=utf-8",
                    "<!doctype html><html><head><title>Sakti Docs</title></head><body><main><h1>Hello World</h1><p>Read the <strong>manual</strong>.</p></main></body></html>",
                ),
                "/redirect" => {
                    TestResponse::text(302, "text/plain", "").header("Location", "/article")
                }
                "/ua-gated" => {
                    let ua = headers
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case("user-agent"))
                        .map(|(_, v)| v.as_str())
                        .unwrap_or("");
                    if method != "GET" {
                        TestResponse::text(405, "text/plain", "method")
                    } else if ua.starts_with("curl/") {
                        TestResponse::text(403, "text/plain", "blocked curl")
                    } else {
                        TestResponse::text(200, "text/plain", "allowed after ua retry")
                    }
                }
                "/gzip" => {
                    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
                    encoder
                        .write_all(b"<html><head><title>Gzip Title</title></head><body><p>compressed body</p></body></html>")
                        .unwrap();
                    let body = encoder.finish().unwrap();
                    TestResponse::text(200, "text/html; charset=utf-8", body)
                        .header("Content-Encoding", "gzip")
                }
                "/missing" => TestResponse::text(404, "text/plain", "nope"),
                "/binary" => {
                    TestResponse::text(200, "application/pdf", b"%PDF-1.4\x00\x01\x02".to_vec())
                }
                "/loop" => TestResponse::text(302, "text/plain", "").header("Location", "/loop"),
                _ => TestResponse::text(404, "text/plain", "unknown"),
            },
        );
        let (addr, server) = spawn_server(handler).await;
        let base = format!("http://{addr}");

        let md = fetch_reply(format!("{base}/article"), "markdown", 10_000).await;
        assert_eq!(md["ok"], true);
        let page = &md["page"];
        assert_eq!(page["final_url"], format!("{base}/article"));
        assert_eq!(page["status"], 200);
        assert!(page["content_type"].as_str().unwrap().contains("text/html"));
        assert_eq!(page["format"], "markdown");
        assert_eq!(page["title"], "Sakti Docs");
        assert!(page["content"].as_str().unwrap().contains("Hello World"));
        assert_eq!(page["truncated"], false);

        let txt = fetch_reply(format!("{base}/article"), "text", 10_000).await;
        assert_eq!(txt["ok"], true);
        assert_eq!(txt["page"]["format"], "text");
        assert!(txt["page"]["content"].as_str().unwrap().contains("manual"));

        let raw = fetch_reply(format!("{base}/article"), "raw", 10_000).await;
        assert_eq!(raw["ok"], true);
        assert_eq!(raw["page"]["format"], "raw");
        assert!(
            raw["page"]["content"]
                .as_str()
                .unwrap()
                .contains("<h1>Hello World</h1>")
        );

        let redir = fetch_reply(format!("{base}/redirect"), "markdown", 10_000).await;
        assert_eq!(redir["ok"], true);
        assert_eq!(redir["page"]["final_url"], format!("{base}/article"));

        let retried = fetch_reply(format!("{base}/ua-gated"), "markdown", 10_000).await;
        assert_eq!(retried["ok"], true);
        assert_eq!(retried["page"]["status"], 200);
        assert!(
            retried["page"]["content"]
                .as_str()
                .unwrap()
                .contains("allowed after ua retry")
        );

        let gzip = fetch_reply(format!("{base}/gzip"), "markdown", 10_000).await;
        assert_eq!(gzip["ok"], true);
        assert_eq!(gzip["page"]["title"], "Gzip Title");
        assert!(
            gzip["page"]["content"]
                .as_str()
                .unwrap()
                .contains("compressed body")
        );

        let missing = fetch_reply(format!("{base}/missing"), "markdown", 10_000).await;
        assert_eq!(missing["ok"], false);
        assert_eq!(missing["code"], "unavailable");
        assert!(missing["message"].as_str().unwrap().contains("404"));

        let binary = fetch_reply(format!("{base}/binary"), "markdown", 10_000).await;
        assert_eq!(binary["ok"], false);
        assert_eq!(binary["code"], "unavailable");
        assert!(binary["message"].as_str().unwrap().contains("binary"));

        let looped = fetch_reply(format!("{base}/loop"), "markdown", 10_000).await;
        assert_eq!(looped["ok"], false);
        assert_eq!(looped["code"], "unavailable");
        assert!(
            looped["message"]
                .as_str()
                .unwrap()
                .contains("Too many HTTP redirects")
        );

        server.abort();
    }

    #[tokio::test]
    async fn timeout_is_exact_and_not_extended_to_the_minimum() {
        let handler: TestHandler =
            Arc::new(|_: &str, _: &str, _: &[(String, String)], _: usize| {
                TestResponse::text(200, "text/plain", "slow").delayed(400)
            });
        let (addr, server) = spawn_server(handler).await;
        let reply = tokio::time::timeout(
            Duration::from_secs(2),
            fetch_reply(format!("http://{addr}/slow"), "markdown", 50),
        )
        .await
        .expect("helper exceeded outer deadline");
        assert_eq!(reply["ok"], false);
        assert_eq!(reply["code"], "timed_out");
        server.abort();
    }

    #[tokio::test]
    async fn transient_retry_and_body_bound_are_enforced() {
        let handler: TestHandler = Arc::new(
            |_: &str, path: &str, _: &[(String, String)], attempt: usize| match path {
                "/transient" => {
                    if attempt == 0 {
                        TestResponse::text(500, "text/plain", "retry").header("Retry-After", "0")
                    } else {
                        TestResponse::text(200, "text/plain", "a".repeat(100).into_bytes())
                    }
                }
                _ => TestResponse::text(404, "text/plain", "unknown"),
            },
        );
        let (addr, server) = spawn_server(handler).await;
        let request = Request {
            url: format!("http://{addr}/transient"),
            method: "GET".into(),
            headers: Vec::new(),
            body: None,
            max_bytes: 32,
            purpose: sakti_web_reader::reader::Purpose::Page,
            retry: Retry::Transient,
        };
        let response = perform_request(request, Instant::now() + Duration::from_secs(5), true)
            .await
            .unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body.len(), 32);
        assert!(response.truncated);
        server.abort();
    }

    #[test]
    fn decompress_bounds_gzip_deflate_and_rejects_bad_streams() {
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(&vec![b'a'; 2000]).unwrap();
        let gz = gz.finish().unwrap();
        let (out, truncated) = decompress_bounded(gz.clone(), Some("gzip"), 1000).unwrap();
        assert_eq!(out.len(), 1000);
        assert!(truncated);

        let (merged, truncated) =
            decompress_bounded(gz.clone(), Some("identity, gzip"), 1000).unwrap();
        assert_eq!(merged.len(), 1000);
        assert!(truncated);

        let (raw, truncated) = decompress_bounded(gz.clone(), Some("identity"), 1000).unwrap();
        assert_eq!(raw, gz);
        assert!(!truncated);

        let (raw, truncated) = decompress_bounded(b"plain".to_vec(), None, 1000).unwrap();
        assert_eq!(raw, b"plain");
        assert!(!truncated);

        let (raw, truncated) = decompress_bounded(b"plain".to_vec(), Some("br"), 1000).unwrap();
        assert_eq!(raw, b"plain");
        assert!(!truncated);

        assert!(decompress_bounded(b"not-gzip".to_vec(), Some("gzip"), 1000).is_err());

        let mut df = DeflateEncoder::new(Vec::new(), Compression::default());
        df.write_all(&vec![b'b'; 2000]).unwrap();
        let df = df.finish().unwrap();
        let (out, truncated) = decompress_bounded(df, Some("deflate"), 1000).unwrap();
        assert_eq!(out.len(), 1000);
        assert!(truncated);
    }
}
