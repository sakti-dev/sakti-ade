//! Standalone settings surface: real private files, synthetic keys, no live providers.
#[allow(dead_code)]
mod support;
#[allow(
    dead_code,
    reason = "Production Pi launch is covered by pi_worker_adapter"
)]
#[path = "../src/harnesses/credentials/mod.rs"]
mod worker_credentials;

use axum::{
    Router, ServiceExt,
    body::{Body, to_bytes},
    http::{Request, header},
};
use serde_json::{Value, json};
use std::{
    fs,
    future::poll_fn,
    net::SocketAddr,
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::Notify;
use worker_credentials::{Probe, router_with};

const ROOT: &str = "/v1/worker-credentials";
const SLOT: &str = "/v1/worker-credentials/pi/openai";
const CHECK: &str = "/v1/worker-credentials/pi/openai/check";
const DUMMY: &str = "DUMMY_TEST_KEY_ONLY";
const OTHER: &str = "DUMMY_REPLACEMENT_ONLY";
const HOST: &str = "127.0.0.1:49713";

struct Data(PathBuf);
impl Data {
    fn new() -> Self {
        let path = std::env::temp_dir().join(support::id());
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }
    fn file(&self) -> PathBuf {
        self.0.join("harnesses/pi/worker-auth/openai.json")
    }
    fn with(&self, probe: Probe) -> Router {
        router_with(
            self.0.clone(),
            HOST.parse().unwrap(),
            probe,
            Duration::from_secs(5),
        )
    }
}
impl Drop for Data {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn never() -> Probe {
    Arc::new(|_, _| panic!("unexpected provider check"))
}

fn request(method: &str, path: &str, body: String) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, HOST)
        .header("x-sakti-settings", "1")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body))
        .unwrap()
}

async fn call<S: ServiceExt<Request<Body>>>(
    mut service: S,
    request: Request<Body>,
) -> Result<S::Response, S::Error> {
    poll_fn(|cx| service.poll_ready(cx)).await?;
    service.call(request).await
}

async fn send(app: &Router, req: Request<Body>, status: u16) -> Value {
    let res = call(app.clone(), req).await.unwrap();
    assert_eq!(res.status().as_u16(), status);
    assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store");
    assert!(
        !res.headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN)
    );
    let body = to_bytes(res.into_body(), 8192).await.unwrap();
    let text = std::str::from_utf8(&body).unwrap();
    assert!(!text.contains("DUMMY_") && !text.contains("worker-auth") && !text.contains("api_key"));
    serde_json::from_slice(&body).unwrap()
}

async fn save(app: &Router, path: &str, key: &str) -> Value {
    send(
        app,
        request("PUT", path, json!({"api_key": key}).to_string()),
        200,
    )
    .await
}

async fn check(app: &Router, path: &str, status: u16) -> Value {
    send(app, request("POST", path, String::new()), status).await
}

async fn list(app: &Router) -> Value {
    send(app, request("GET", ROOT, String::new()), 200).await
}

#[tokio::test]
async fn frozen_json_cases_and_passive_reads() {
    let data = Data::new();
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    let app = data.with(Arc::new(move |p, key| {
        assert!(p == "openai" && key == DUMMY);
        let n = seen.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move { Some(if n == 0 { 204 } else { 401 }) })
    }));
    let cases = support::fixture("worker-credentials/cases");
    for (index, case) in cases.as_array().unwrap().iter().enumerate() {
        if index == 4 {
            continue; // See replacement race below.
        }
        let body = &case["request_body"];
        let req = request(
            case["method"].as_str().unwrap(),
            case["path"].as_str().unwrap(),
            if body.is_null() {
                String::new()
            } else {
                body.to_string()
            },
        );
        let got = send(&app, req, case["status"].as_u64().unwrap() as u16).await;
        assert_eq!(got, case["response_body"]);
        if index == 0 {
            assert!(!data.0.join("harnesses").exists());
        }
    }
    assert_eq!(count.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn every_slot_round_trips_in_its_adapter_format_and_restart_resets_checks() {
    let data = Data::new();
    let count = Arc::new(AtomicUsize::new(0));
    let calls = count.clone();
    let app = data.with(Arc::new(move |provider, key| {
        assert_eq!(key, format!("DUMMY_{provider}"));
        calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Some(200) })
    }));
    let slots = [
        ("antigravity", "google", "GEMINI_API_KEY"),
        ("codex", "openai", "OPENAI_API_KEY"),
        ("pi", "anthropic", "ANTHROPIC_API_KEY"),
        ("pi", "google", "GEMINI_API_KEY"),
        ("pi", "mistral", "MISTRAL_API_KEY"),
        ("pi", "openai", "OPENAI_API_KEY"),
        ("pi", "openrouter", "OPENROUTER_API_KEY"),
    ];
    for (agent, provider, var) in slots {
        let path = format!("{ROOT}/{agent}/{provider}");
        let key = format!("DUMMY_{provider}");
        assert_eq!(save(&app, &path, &key).await["auth_status"], "not_checked");
        let file = data.0.join("harnesses").join(agent).join(if agent == "pi" {
            format!("worker-auth/{provider}.json")
        } else {
            "worker-auth.json".into()
        });
        let meta = file.metadata().unwrap();
        assert_eq!(meta.mode() & 0o777, 0o600);
        assert_eq!(meta.nlink(), 1);
        let doc: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(doc, json!({(var):key}));
        if agent == "pi" {
            assert_eq!(
                worker_credentials::read_pi_key(&data.0, provider).unwrap(),
                Some(key.clone())
            );
        }
        assert_eq!(
            check(&app, &format!("{path}/check"), 200).await["auth_status"],
            "verified"
        );
        assert_eq!(save(&app, &path, &key).await["auth_status"], "verified");
        assert_eq!(file.metadata().unwrap().ino(), meta.ino());
    }
    let fresh = list(&data.with(never())).await;
    assert!(fresh["credentials"].as_array().unwrap().iter().all(|row| {
        row["auth_status"] == "not_checked"
            && (row["storage"] == "external" || row["configured"] == true)
    }));
    for (agent, provider, _) in slots {
        let path = format!("{ROOT}/{agent}/{provider}");
        assert_eq!(save(&app, &path, OTHER).await["auth_status"], "not_checked");
        for _ in 0..2 {
            assert_eq!(
                send(&app, request("DELETE", &path, String::new()), 200).await["configured"],
                false
            );
        }
    }
    assert_eq!(count.load(Ordering::SeqCst), 7);
    assert_eq!(
        list(&app).await,
        support::fixture("worker-credentials/cases")[0]["response_body"]
    );
}

#[tokio::test]
async fn replace_clear_and_aba_while_verifying_cannot_publish_a_stale_result() {
    let data = Data::new();
    let cases = support::fixture("worker-credentials/cases");
    for change in ["replace", "clear", "aba"] {
        let started = Arc::new(Notify::new());
        let finish = Arc::new(Notify::new());
        let (entered, release) = (started.clone(), finish.clone());
        let app = data.with(Arc::new(move |_, _| {
            let (entered, release) = (entered.clone(), release.clone());
            Box::pin(async move {
                entered.notify_one();
                release.notified().await;
                Some(200)
            })
        }));
        save(&app, SLOT, DUMMY).await;
        let busy = app.clone();
        let task = tokio::spawn(async move { check(&busy, CHECK, 409).await });
        tokio::time::timeout(Duration::from_secs(2), started.notified())
            .await
            .unwrap();
        assert_eq!(
            check(&app, CHECK, 409).await,
            json!({"code":"check_in_progress"})
        );
        save(&app, &format!("{ROOT}/codex/openai"), OTHER).await;
        if change == "clear" {
            send(&app, request("DELETE", SLOT, String::new()), 200).await;
        } else {
            save(&app, SLOT, OTHER).await;
            if change == "aba" {
                save(&app, SLOT, DUMMY).await;
            }
        }
        finish.notify_one();
        assert_eq!(task.await.unwrap(), cases[4]["response_body"]);
        let status = &list(&app).await["credentials"][6];
        assert_eq!(status["auth_status"], "not_checked");
        assert_eq!(status["configured"], change != "clear");
    }
}

#[tokio::test]
async fn unavailable_timeout_and_caller_cancellation_release_the_slot() {
    let data = Data::new();
    for code in [Some(302), Some(403), Some(500), None] {
        let app = data.with(Arc::new(move |_, _| Box::pin(async move { code })));
        save(&app, SLOT, DUMMY).await;
        assert_eq!(check(&app, CHECK, 200).await["auth_status"], "unavailable");
    }
    let wait: Probe = Arc::new(|_, _| Box::pin(std::future::pending()));
    let app = router_with(
        data.0.clone(),
        HOST.parse().unwrap(),
        wait,
        Duration::from_millis(40),
    );
    let clone = app.clone();
    let task = tokio::spawn(async move { check(&clone, CHECK, 200).await });
    tokio::task::yield_now().await;
    task.abort();
    let _ = task.await;
    for _ in 0..2 {
        assert_eq!(check(&app, CHECK, 200).await["auth_status"], "unavailable");
    }
}

#[tokio::test]
async fn strict_guard_before_body_and_storage_even_with_ipv6_or_duplicate_headers() {
    let data = Data::new();
    for addr in [HOST, "[::1]:52431"] {
        let bound: SocketAddr = addr.parse().unwrap();
        let app = router_with(data.0.clone(), bound, never(), Duration::from_secs(1));
        for method in ["PUT", "POST", "DELETE"] {
            for fault in [
                "origin",
                "missing",
                "duplicate",
                "wrong",
                "dns",
                "port",
                "hosts",
            ] {
                let path = if method == "POST" { CHECK } else { SLOT };
                let mut req = request(method, path, "not json".into());
                let headers = req.headers_mut();
                headers.insert(header::HOST, addr.parse().unwrap());
                match fault {
                    "origin" => {
                        headers.insert(header::ORIGIN, "null".parse().unwrap());
                    }
                    "missing" => {
                        headers.remove("x-sakti-settings");
                    }
                    "duplicate" => {
                        headers.append("x-sakti-settings", "1".parse().unwrap());
                    }
                    "wrong" => {
                        headers.insert("x-sakti-settings", "0".parse().unwrap());
                    }
                    "dns" => {
                        headers.insert(header::HOST, "localhost:49713".parse().unwrap());
                    }
                    "port" => {
                        headers.insert(header::HOST, "127.0.0.1:0".parse().unwrap());
                    }
                    _ => {
                        headers.append(header::HOST, addr.parse().unwrap());
                    }
                }
                assert_eq!(send(&app, req, 403).await, json!({"code":"forbidden"}));
            }
        }
        let mut ok = request("DELETE", SLOT, String::new());
        ok.headers_mut().insert(header::HOST, addr.parse().unwrap());
        assert_eq!(send(&app, ok, 200).await["configured"], false);
        assert!(!data.0.join("harnesses").exists());
    }
}

#[tokio::test]
async fn malformed_requests_never_replace_the_saved_key_or_probe() {
    let data = Data::new();
    let app = data.with(never());
    save(&app, SLOT, DUMMY).await;
    for body in [
        r#"{"api_key":"a","api_key":"b"}"#,
        r#"{"api_key":"a","url":"https://example.invalid"}"#,
        r#"{"api_key":null}"#,
        r#"{"api_key":"not allowed"}"#,
        r#"{"api_key":"x\u007f"}"#,
        r#"{"api_key":"é"}"#,
        r#"{"api_key":""}"#,
        r#"["x"]"#,
        "{}",
        "null",
        "{",
    ] {
        assert_eq!(
            send(&app, request("PUT", SLOT, body.into()), 400).await,
            json!({"code":"invalid_request"})
        );
    }
    for len in [4097, 65537] {
        let body = json!({"api_key":"X".repeat(len)}).to_string();
        send(&app, request("PUT", SLOT, body), 400).await;
    }
    let mut wrong = request("PUT", SLOT, json!({"api_key":"x"}).to_string());
    wrong
        .headers_mut()
        .insert(header::CONTENT_TYPE, "text/plain".parse().unwrap());
    send(&app, wrong, 400).await;
    for (method, path, code) in [
        ("POST", SLOT, 405),
        ("GET", SLOT, 405),
        ("OPTIONS", ROOT, 405),
        ("PUT", CHECK, 405),
        ("POST", "/v1/worker-credentials/pi/unknown/check", 404),
        (
            "POST",
            "/v1/worker-credentials/mistral-vibe/mistral/check",
            404,
        ),
        ("DELETE", "/v1/worker-credentials/codex/google", 404),
        ("DELETE", "/v1/worker-credentials/pi/%2Ftmp", 404),
        (
            "POST",
            "/v1/worker-credentials/pi/openai/check?target=elsewhere",
            400,
        ),
    ] {
        let label = match code {
            400 => "invalid_request",
            404 => "credential_slot_not_found",
            _ => "method_not_allowed",
        };
        assert_eq!(
            send(&app, request(method, path, String::new()), code).await,
            json!({"code":label})
        );
    }
    for (method, path) in [("DELETE", SLOT), ("POST", CHECK), ("GET", ROOT)] {
        send(&app, request(method, path, "{}".into()), 400).await;
    }
    assert_eq!(
        worker_credentials::read_pi_key(&data.0, "openai")
            .unwrap()
            .as_deref(),
        Some(DUMMY)
    );
    let boundary = "!".repeat(4096);
    save(&app, SLOT, &boundary).await;
    assert_eq!(
        worker_credentials::read_pi_key(&data.0, "openai").unwrap(),
        Some(boundary)
    );
}

#[tokio::test]
async fn unsafe_file_or_directory_never_reads_replaces_or_removes_the_target() {
    for fault in [
        "hardlink",
        "file-link",
        "dir-link",
        "file-mode",
        "dir-mode",
        "extra",
        "duplicate",
        "foreign",
    ] {
        let data = Data::new();
        let app = data.with(never());
        save(&app, SLOT, DUMMY).await;
        let file = data.file();
        let extra = data.0.join("untouched");
        let parent = file.parent().unwrap();
        match fault {
            "hardlink" => fs::hard_link(&file, &extra).unwrap(),
            "file-link" => {
                fs::rename(&file, &extra).unwrap();
                symlink(&extra, &file).unwrap();
            }
            "dir-link" => {
                fs::rename(parent, &extra).unwrap();
                symlink(&extra, parent).unwrap();
            }
            "file-mode" => fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap(),
            "dir-mode" => fs::set_permissions(parent, fs::Permissions::from_mode(0o777)).unwrap(),
            "extra" => fs::write(&file, r#"{"OPENAI_API_KEY":"a","x":"b"}"#).unwrap(),
            "duplicate" => {
                fs::write(&file, r#"{"OPENAI_API_KEY":"a","OPENAI_API_KEY":"b"}"#).unwrap()
            }
            _ => fs::write(&file, r#"{"GEMINI_API_KEY":"a"}"#).unwrap(),
        }
        let original = fs::read(&file).unwrap();
        for (method, path) in [
            ("GET", ROOT),
            ("POST", CHECK),
            ("PUT", SLOT),
            ("DELETE", SLOT),
        ] {
            let body = if method == "PUT" {
                json!({"api_key":OTHER}).to_string()
            } else {
                String::new()
            };
            assert_eq!(
                send(&app, request(method, path, body), 503).await,
                json!({"code":"store_unavailable"})
            );
        }
        assert!(worker_credentials::read_pi_key(&data.0, "openai").is_err());
        assert_eq!(fs::read(&file).unwrap(), original);
    }
}

#[tokio::test]
#[ignore = "run after mounting the settings router in the production binary"]
async fn joined_host_native_settings_smoke_does_not_probe_or_log_keys() {
    let case = support::Case::new();
    fs::set_permissions(case.0.join("data"), fs::Permissions::from_mode(0o700)).unwrap();
    let host = case.start().await;
    let log = fs::read_dir(&case.0)
        .unwrap()
        .flatten()
        .find(|e| uuid::Uuid::parse_str(&e.file_name().to_string_lossy()).is_ok())
        .unwrap()
        .path();
    let addr = fs::read_to_string(&log)
        .unwrap()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|v| v["fields"]["event"] == "host_started")
        .unwrap()["fields"]["address"]
        .as_str()
        .unwrap()
        .parse::<SocketAddr>()
        .unwrap();
    assert!(addr.ip().is_loopback());
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let url = format!("http://{addr}{SLOT}");
    let before = case.events();
    assert_eq!(host.get(ROOT).await["credentials"][6]["configured"], false);
    let body = json!({"api_key":DUMMY}).to_string();
    assert_eq!(
        host.request(reqwest::Method::PUT, SLOT, body.clone(), 403)
            .await,
        json!({"code":"forbidden"})
    );
    let put = client
        .put(&url)
        .header("x-sakti-settings", "1")
        .header(header::CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .await
        .unwrap();
    assert_eq!(put.status(), 200);
    assert!(!put.text().await.unwrap().contains(DUMMY));
    assert_eq!(host.get(ROOT).await["credentials"][6]["configured"], true);
    assert_eq!(
        client
            .delete(url)
            .header("x-sakti-settings", "1")
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(host.get(ROOT).await["credentials"][6]["configured"], false);
    assert_eq!(case.events(), before);
    host.stop().await;
    assert!(!fs::read_to_string(log).unwrap().contains(DUMMY));
}
