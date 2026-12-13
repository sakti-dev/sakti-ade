//! Isolated router + SQLite + actual RunPort boundary; no provider credentials or sibling modules.
#[allow(
    dead_code,
    reason = "Standalone service uses one Host connection policy"
)]
#[path = "../src/db/shared.rs"]
mod db;
#[path = "../src/missions/specify/mod.rs"]
mod specify;
use reqwest::{Client, Method};
use rusqlite::{Connection, params};
use sakti_protocol::{LeaderAttemptStatus, Mission};
use sakti_runtime_contract::{
    DispatchState, RunCompletion, RunErrorCode, RunEvent, RunFailure, RunPort, RunPurpose,
    RunRequest,
};
use serde_json::{Value, json};
use specify::{Ports, Specify};
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::{Notify, Semaphore, watch},
    task::JoinHandle,
};
use uuid::Uuid;

const MISSION: &str = include_str!("../../../tests/fixtures/protocol/mission/mission.json");
const SAVE: &str = include_str!("../../../tests/fixtures/protocol/specify/save-spec.json");
const SUBMIT: &str = include_str!("../../../tests/fixtures/protocol/specify/submit.json");
fn uid() -> String {
    Uuid::new_v4().to_string()
}
fn draft(n: u32, text: &str) -> Value {
    json!({"request_id":uid(),"expected_revision":n,"content":{"markdown":text,"projects":[]}})
}
fn submit(text: &str) -> Value {
    json!({"request_id":uid(),"text":text,"selection":null})
}
fn approval(n: u32) -> Value {
    json!({"request_id":uid(),"revision":n})
}

#[derive(Default)]
struct Peer {
    calls: Mutex<Vec<RunRequest>>,
    reaped: AtomicBool,
    draft_ready: Notify,
    draft_gate: Mutex<Option<Arc<Semaphore>>>,
    candidate: Mutex<Option<String>>,
}
impl Peer {
    fn port(self: &Arc<Self>) -> RunPort {
        let peer = self.clone();
        Arc::new(move |req, tx, mut stop| {
            let peer = peer.clone();
            Box::pin(async move {
                peer.calls.lock().unwrap().push(req.clone());
                if req.purpose == RunPurpose::SpecificationDraft {
                    let gate = peer.draft_gate.lock().unwrap().clone();
                    if let Some(g) = gate {
                        peer.draft_ready.notify_one();
                        tokio::select! {
                            _=g.acquire()=>{},
                            _=stop.changed()=>return Err(RunFailure{code:RunErrorCode::Cancelled,dispatch:DispatchState::Dispatched}),
                        }
                    }
                    let candidate = peer
                        .candidate
                        .lock()
                        .unwrap()
                        .clone()
                        .unwrap_or_else(|| "null".into());
                    tx.send(RunEvent::TextDelta(candidate)).await.unwrap();
                } else {
                    match req.prompt.as_str() {
                        "hold" => {
                            tx.send(RunEvent::TextDelta("durable partial".into()))
                                .await
                                .unwrap();
                            while !*stop.borrow() {
                                if stop.changed().await.is_err() {
                                    break;
                                }
                            }
                            tokio::time::sleep(Duration::from_millis(30)).await;
                            peer.reaped.store(true, Ordering::SeqCst);
                            return Err(RunFailure {
                                code: RunErrorCode::Cancelled,
                                dispatch: DispatchState::Dispatched,
                            });
                        }
                        "fail" => {
                            tx.send(RunEvent::TextDelta("failed partial".into()))
                                .await
                                .unwrap();
                            return Err(RunFailure {
                                code: RunErrorCode::Timeout,
                                dispatch: DispatchState::Dispatched,
                            });
                        }
                        "preflight" => {
                            return Err(RunFailure {
                                code: RunErrorCode::PolicyUnsupported,
                                dispatch: DispatchState::NotDispatched,
                            });
                        }
                        "full" | "overflow" => {
                            for _ in 0..32 {
                                tx.send(RunEvent::TextDelta("x".repeat(1024)))
                                    .await
                                    .unwrap();
                            }
                            if req.prompt == "overflow" {
                                tx.send(RunEvent::TextDelta("x".into())).await.unwrap();
                            }
                        }
                        _ => {
                            tx.send(RunEvent::TextDelta(format!("reply:{}", req.prompt)))
                                .await
                                .unwrap();
                        }
                    }
                }
                Ok(RunCompletion {
                    provider_session_id: None,
                })
            })
        })
    }
}
struct Fixture {
    root: PathBuf,
    mission: Arc<Mutex<Mission>>,
    peer: Arc<Peer>,
    ports: Ports,
    service: Specify,
    base: String,
    server: JoinHandle<()>,
    client: Client,
}
impl Fixture {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("sakti-specify-{}", uid()));
        fs::create_dir(&root).unwrap();
        let mut m: Mission = serde_json::from_str(MISSION).unwrap();
        m.leader_attempt.status = LeaderAttemptStatus::Completed;
        m.leader_attempt.assistant_text = "Specify is ready.".into();
        let conn = Connection::open(root.join("host.sqlite3")).unwrap();
        conn.execute_batch(
            "PRAGMA foreign_keys=ON; CREATE TABLE mission_approvals(mission_id TEXT PRIMARY KEY);",
        )
        .unwrap();
        conn.execute("INSERT INTO mission_approvals VALUES(?)", [&m.mission_id])
            .unwrap();
        conn.execute_batch(include_str!("../sql/migrations/005-delivery-gate.sql"))
            .unwrap();
        conn.execute_batch(include_str!("../sql/migrations/006-specify.sql"))
            .unwrap();
        let id = m.mission_id.clone();
        let m = Arc::new(Mutex::new(m));
        let m2 = m.clone();
        let peer = Arc::new(Peer::default());
        let ports = Ports {
            mission: Arc::new(move |id| {
                let m = m2.lock().unwrap().clone();
                Box::pin(async move {
                    if m.mission_id == id {
                        Ok(m)
                    } else {
                        Err("mission_not_found".into())
                    }
                })
            }),
            validate_agent: Arc::new(|s| {
                Box::pin(async move {
                    match s.configuration.agent_id.as_str() {
                        "codex" | "pi" | "mistral-vibe" => Ok(s),
                        "unavailable" => Err("agent_unavailable".into()),
                        _ => Err("unknown_agent".into()),
                    }
                })
            }),
            build_preparation: Arc::new(|_| Box::pin(async { Ok(None) })),
            run: peer.port(),
        };
        let service = specify::open(&root, ports.clone()).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = specify::router(service.clone());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self {
            root,
            mission: m,
            peer,
            ports,
            service,
            base: format!("http://{addr}/v1/missions/{id}"),
            server,
            client: Client::new(),
        }
    }
    fn db(&self) -> Connection {
        Connection::open(self.root.join("host.sqlite3")).unwrap()
    }
    fn pump(&self) -> (watch::Sender<bool>, JoinHandle<Result<(), String>>) {
        let s = self.service.clone();
        let (tx, rx) = watch::channel(false);
        (tx, tokio::spawn(async move { s.run_pending(rx).await }))
    }
    async fn http(&self, method: Method, path: &str, body: Option<&Value>) -> (u16, Value) {
        let mut req = self.client.request(method, format!("{}{path}", self.base));
        if let Some(v) = body {
            req = req
                .header("content-type", "application/json")
                .body(v.to_string());
        }
        let resp = req.timeout(Duration::from_secs(8)).send().await.unwrap();
        assert_eq!(resp.headers()["cache-control"], "no-store");
        let status = resp.status().as_u16();
        (
            status,
            serde_json::from_slice(&resp.bytes().await.unwrap()).unwrap(),
        )
    }
    async fn post(&self, path: &str, body: &Value) -> (u16, Value) {
        self.http(Method::POST, path, Some(body)).await
    }
    async fn save(&self, v: &Value) -> (u16, Value) {
        self.http(Method::PUT, "/specification", Some(v)).await
    }
    async fn get(&self, path: &str) -> Value {
        let (s, v) = self.http(Method::GET, path, None).await;
        assert_eq!(s, 200);
        v
    }
    async fn wait_turn(&self, id: &str, want: &str, partial: Option<&str>) -> Value {
        tokio::time::timeout(Duration::from_secs(6), async {
            loop {
                let c = self.get("/conversation").await;
                if let Some(t) = c["turns"].as_array().unwrap().iter().find(|t| {
                    t["turn_id"] == id
                        && t["status"] == want
                        && partial.is_none_or(|p| t["assistant_text"] == p)
                }) {
                    return t.clone();
                }
                tokio::time::sleep(Duration::from_millis(12)).await;
            }
        })
        .await
        .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn replay_busy_cancel_and_reap_are_turn_scoped() {
    let f = Fixture::start().await;
    let mut q: Value = serde_json::from_str(SUBMIT).unwrap();
    let legacy = f.mission.lock().unwrap().conversation_id.clone();
    let bad = json!({"request_id":uid(),"expected_turn_id":legacy});
    assert_eq!(
        f.post("/turns/cancel", &bad).await,
        (409, json!({"code":"turn_conflict"}))
    );
    f.mission.lock().unwrap().leader_attempt.status = LeaderAttemptStatus::Running;
    assert_eq!(f.post("/turns", &q).await.1["code"], "conversation_busy");
    f.mission.lock().unwrap().leader_attempt.status = LeaderAttemptStatus::Completed;
    q["text"] = json!("hold");
    let (s, t) = f.post("/turns", &q).await;
    assert_eq!(s, 202);
    let id = t["turn_id"].as_str().unwrap();
    let mut altered = q.clone();
    altered["text"] = json!("changed");
    assert_eq!(
        f.post("/turns", &altered).await.1["code"],
        "request_id_conflict"
    );
    assert_eq!(
        f.post("/turns", &submit("other")).await.1["code"],
        "conversation_busy"
    );
    let (stop, driver) = f.pump();
    f.wait_turn(id, "running", Some("durable partial")).await;
    assert!(!f.peer.reaped.load(Ordering::SeqCst)); // Client connection/GET finished, process remains live.
    assert_eq!(f.post("/turns", &q).await.0, 200);
    let cancel = json!({"request_id":uid(),"expected_turn_id":id});
    let (s, t) = f.post("/turns/cancel", &cancel).await;
    assert_eq!(s, 200);
    assert_eq!(t["status"], "cancelled");
    assert!(f.peer.reaped.load(Ordering::SeqCst));
    assert_eq!(t["assistant_text"], "durable partial");
    stop.send_replace(true);
    driver.await.unwrap().unwrap();
    let (_, new) = f.post("/turns", &submit("next")).await;
    assert_eq!(f.post("/turns/cancel", &cancel).await.1, t);
    assert_eq!(
        f.post(
            "/turns/cancel",
            &json!({"request_id":uid(),"expected_turn_id":id})
        )
        .await
        .1["code"],
        "turn_conflict"
    );
    let (_, queued) = f
        .post(
            "/turns/cancel",
            &json!({"request_id":uid(),"expected_turn_id":new["turn_id"]}),
        )
        .await;
    assert_eq!(queued["status"], "cancelled");
    assert_eq!(
        f.get("/conversation").await["turns"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
}
#[tokio::test]
async fn completed_history_survives_switches_and_skips_failed_exchanges() {
    let f = Fixture::start().await;
    let (stop, driver) = f.pump();
    for (provider, prompt, state) in [
        ("codex", " A\n", "completed"),
        ("pi", "fail", "failed"),
        ("pi", "B", "completed"),
        ("codex", "A again", "completed"),
        ("codex", "preflight", "failed"),
    ] {
        let mut q = submit(prompt);
        q["selection"] = json!({"configuration":{"agent_id":provider,"model":null,"options":{}},"profile_id":null});
        let (s, t) = f.post("/turns", &q).await;
        assert_eq!(s, 202);
        let t = f
            .wait_turn(t["turn_id"].as_str().unwrap(), state, None)
            .await;
        if prompt == "fail" {
            assert_eq!(t["assistant_text"], "failed partial");
        }
    }
    stop.send_replace(true);
    driver.await.unwrap().unwrap();
    let calls = f.peer.calls.lock().unwrap();
    let a = calls.iter().find(|c| c.prompt == "A again").unwrap();
    assert_eq!(
        a.history
            .iter()
            .map(|x| x.user.as_str())
            .collect::<Vec<_>>(),
        vec![
            "Search API and native Client share a contract.",
            " A\n",
            "B"
        ]
    );
    assert_eq!(a.selection.configuration.agent_id, "codex");
    assert_eq!(calls.iter().filter(|c| c.prompt == "preflight").count(), 1);
    assert_eq!(
        f.db()
            .query_row(
                "SELECT dispatch_evidence FROM specify_turns WHERE prompt='preflight'",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
        "not_dispatched"
    );
}

#[tokio::test]
async fn revision_cas_replay_gate_and_mirror_repair() {
    let f = Fixture::start().await;
    let v: Value = serde_json::from_str(SAVE).unwrap();
    let (s, r1) = f.save(&v).await;
    assert_eq!(s, 201);
    assert_eq!(r1["content"], v["content"]);
    let proof = approval(1);
    assert_eq!(f.post("/specification/approval", &proof).await.1, r1);
    let v2 = draft(1, "  new\n");
    assert_eq!(f.save(&v2).await.0, 201);
    assert_eq!(f.save(&v).await, (200, r1.clone()));
    let conflict = f.save(&draft(1, "stale")).await;
    assert_eq!(conflict.0, 409);
    assert_eq!(conflict.1["specification"]["approved_revision"], 1);
    assert_eq!(
        f.post("/specification/approval", &approval(1)).await.1["code"],
        "specification_conflict"
    );
    let m = f.mission.lock().unwrap().mission_id.clone();
    assert_eq!(
        f.service
            .approved_revision(m.clone(), 1)
            .await
            .unwrap()
            .unwrap()
            .content
            .markdown,
        r1["content"]["markdown"].as_str().unwrap()
    );
    f.post("/specification/approval", &approval(2)).await;
    assert_eq!(f.post("/specification/approval", &proof).await.1, r1);
    assert_eq!(f.get("/specification").await["approved_revision"], 2);
    assert_eq!(f.get("/specification/revisions/1").await, r1);
    let dest = f
        .root
        .join("missions")
        .join(&m)
        .join("specification/revisions/1/SPEC.md");
    fs::write(&dest, "external edit").unwrap();
    let appendix = dest.with_file_name("33333333-3333-4333-8333-333333333333.md");
    fs::remove_file(&appendix).unwrap();
    let _reopened = specify::open(&f.root, f.ports.clone()).unwrap();
    assert_eq!(
        fs::read_to_string(&dest).unwrap(),
        v["content"]["markdown"].as_str().unwrap()
    );
    assert!(appendix.is_file());
    let outside = f.root.join("untouched.md");
    fs::write(&outside, "not a specification").unwrap();
    fs::remove_file(&dest).unwrap();
    std::os::unix::fs::symlink(&outside, &dest).unwrap();
    let _repair = specify::open(&f.root, f.ports.clone()).unwrap();
    assert_eq!(fs::read_to_string(&outside).unwrap(), "not a specification");
    assert!(
        !fs::symlink_metadata(&dest)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    f.db()
        .execute(
            "UPDATE mission_delivery_gate SET build_id=? WHERE mission_id=?",
            params![uid(), m],
        )
        .unwrap();
    assert_eq!(
        f.save(&draft(2, "blocked")).await.1["code"],
        "mission_not_in_specify"
    );
    assert_eq!(
        f.post("/turns", &submit("blocked")).await.1["code"],
        "mission_not_in_specify"
    );
    assert_eq!(
        f.post("/specification/approval", &approval(2)).await.1["code"],
        "mission_not_in_specify"
    );
    assert_eq!(f.post("/specification/approval", &proof).await.1, r1);
}

#[tokio::test]
async fn restart_dispatches_only_queued_and_keeps_partial() {
    let f = Fixture::start().await;
    let (_, t) = f.post("/turns", &submit("crashed")).await;
    f.db()
        .execute(
            "UPDATE specify_turns SET state='running',reply='before crash' WHERE turn_id=?",
            [t["turn_id"].as_str().unwrap()],
        )
        .unwrap();
    // No live old process; imitate crash after persistence but before terminal commit.
    let _recovered = specify::open(&f.root, f.ports.clone()).unwrap();
    assert_eq!(
        f.wait_turn(
            t["turn_id"].as_str().unwrap(),
            "interrupted",
            Some("before crash")
        )
        .await["error_code"],
        "host_interrupted"
    );
    let (_, queued) = f.post("/turns", &submit("once")).await;
    let restarted = specify::open(&f.root, f.ports.clone()).unwrap();
    let (stop, rx) = watch::channel(false);
    let driver = tokio::spawn(async move { restarted.run_pending(rx).await });
    f.wait_turn(queued["turn_id"].as_str().unwrap(), "completed", None)
        .await;
    stop.send_replace(true);
    driver.await.unwrap().unwrap();
    let calls = f.peer.calls.lock().unwrap();
    assert_eq!(calls.iter().filter(|r| r.prompt == "once").count(), 1);
    assert!(
        !calls
            .iter()
            .any(|r| r.prompt == "crashed"
                || r.history.iter().any(|e| e.assistant == "before crash"))
    );
}

#[tokio::test]
async fn structured_candidate_is_a_separate_cas_not_an_approval() {
    let f = Fixture::start().await;
    *f.peer.candidate.lock().unwrap() =
        Some(r#"{"markdown":"leader candidate","projects":[]}"#.into());
    let gate = Arc::new(Semaphore::new(0));
    *f.peer.draft_gate.lock().unwrap() = Some(gate.clone());
    let (stop, driver) = f.pump();
    let (_, t) = f.post("/turns", &submit("first")).await;
    let id = t["turn_id"].as_str().unwrap();
    tokio::time::timeout(Duration::from_secs(5), f.peer.draft_ready.notified())
        .await
        .unwrap();
    assert_eq!(
        f.wait_turn(id, "completed", None).await["assistant_text"],
        "reply:first"
    );
    assert_eq!(f.save(&draft(0, "user wins")).await.0, 201);
    *f.peer.draft_gate.lock().unwrap() = None;
    gate.add_permits(1);
    // Serial pump processes this next job only after attempting the stale candidate write.
    let (_, t) = f.post("/turns", &submit("second")).await;
    f.wait_turn(t["turn_id"].as_str().unwrap(), "completed", None)
        .await;
    let current = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let s = f.get("/specification").await;
            if s["current"]["revision"] == 2 {
                break s;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(current["current"]["source_turn_id"], t["turn_id"]);
    assert_eq!(current["approved_revision"], Value::Null);
    assert_eq!(
        f.get("/specification/revisions/1").await["content"]["markdown"],
        "user wins"
    );
    *f.peer.candidate.lock().unwrap() =
        Some(r#"{"markdown":"x","projects":[],"approve":true}"#.into());
    let (_, bad) = f.post("/turns", &submit("malformed candidate")).await;
    f.wait_turn(bad["turn_id"].as_str().unwrap(), "completed", None)
        .await;
    let (_, next) = f.post("/turns", &submit("after bad candidate")).await;
    f.wait_turn(next["turn_id"].as_str().unwrap(), "completed", None)
        .await;
    assert_eq!(f.get("/specification").await["current"]["revision"], 2);
    stop.send_replace(true);
    driver.await.unwrap().unwrap();
}
#[tokio::test]
async fn bounded_turns_and_whole_completed_suffix() {
    let f = Fixture::start().await;
    let (stop, driver) = f.pump();
    for prompt in ["full", "full", "overflow", "history after"] {
        let (s, t) = f.post("/turns", &submit(prompt)).await;
        assert_eq!(s, 202);
        let state = if prompt == "overflow" {
            "failed"
        } else {
            "completed"
        };
        let t = f
            .wait_turn(t["turn_id"].as_str().unwrap(), state, None)
            .await;
        if matches!(prompt, "full" | "overflow") {
            assert_eq!(t["assistant_text"].as_str().unwrap().len(), 32768);
        }
        if prompt == "overflow" {
            assert_eq!(t["error_code"], "reply_too_large");
        }
    }
    stop.send_replace(true);
    driver.await.unwrap().unwrap();
    let calls = f.peer.calls.lock().unwrap();
    let history = &calls
        .iter()
        .find(|r| r.prompt == "history after")
        .unwrap()
        .history;
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].user, "full");
    assert_eq!(history[0].assistant.len(), 32768);
}
#[tokio::test]
async fn malformed_scope_budget_unknown_and_conflicting_identity_write_nothing() {
    let f = Fixture::start().await;
    let mut bad = submit("text");
    bad["selection"] =
        json!({"configuration":{"agent_id":"other","model":null,"options":{}},"profile_id":null});
    assert_eq!(f.post("/turns", &bad).await.1["code"], "unknown_agent");
    bad["selection"]["configuration"]["agent_id"] = json!("unavailable");
    assert_eq!(f.post("/turns", &bad).await.0, 422);
    assert_eq!(f.post("/turns", &submit(&"a".repeat(8193))).await.0, 413);
    assert_eq!(f.post("/turns", &submit(&"a".repeat(66000))).await.0, 413);
    let mut v = draft(0, "spec");
    v["content"]["projects"] = json!([{"project_id":uid(),"markdown":"unknown"}]);
    assert_eq!(f.save(&v).await.0, 400);
    v["content"]["projects"] = json!([]);
    v["content"]["markdown"] = json!("a".repeat(48 * 1024 + 1));
    assert_eq!(f.save(&v).await.0, 413);
    v["content"]["markdown"] = json!("\u{1}".repeat(12 * 1024));
    assert_eq!(f.save(&v).await.0, 413);
    assert_eq!(
        f.post(
            "/turns",
            &json!({"request_id":uid(),"text":"missing selection"})
        )
        .await
        .0,
        400
    );
    for table in [
        "specify_turns",
        "specify_operations",
        "specify_revisions",
        "mission_delivery_gate",
    ] {
        assert_eq!(
            f.db()
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                    .get::<_, u32>(0))
                .unwrap(),
            0
        );
    }
    let q = submit("exact");
    let (_, turn) = f.post("/turns", &q).await;
    let mut q2 = q.clone();
    q2["selection"] = turn["selection"].clone();
    assert_eq!(f.post("/turns", &q2).await.1["code"], "request_id_conflict");
    let url = format!(
        "http://{}/v1/missions/{}/turns",
        f.base.split('/').nth(2).unwrap(),
        uid()
    );
    let r = f.client.post(url).body(q.to_string()).send().await.unwrap();
    assert_eq!(r.status().as_u16(), 409);
}

#[tokio::test]
async fn failed_gate_write_rolls_back_new_revision_and_counter_does_not_wrap() {
    let f = Fixture::start().await;
    let conn = f.db();
    conn.execute_batch("CREATE TRIGGER forbid_gate BEFORE INSERT ON mission_delivery_gate BEGIN SELECT RAISE(ABORT,'rollback'); END;").unwrap();
    let q = draft(0, "original");
    assert_eq!(f.save(&q).await.0, 503);
    for table in [
        "specify_revisions",
        "specify_operations",
        "mission_delivery_gate",
    ] {
        assert_eq!(
            conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r
                .get::<_, u32>(0))
                .unwrap(),
            0
        );
    }
    conn.execute_batch("DROP TRIGGER forbid_gate").unwrap();
    assert_eq!(f.save(&q).await.0, 201);
    let a = approval(1);
    let s = draft(1, "new");
    let ((approve_status, _), (save_status, _)) =
        tokio::join!(f.post("/specification/approval", &a), f.save(&s));
    assert_eq!(save_status, 201);
    assert!(matches!(approve_status, 200 | 409));
    let state = f.get("/specification").await;
    assert_eq!(state["current"]["revision"], 2);
    assert_eq!(
        state["approved_revision"],
        if approve_status == 200 {
            json!(1)
        } else {
            Value::Null
        }
    );
    conn.execute(
        "UPDATE mission_delivery_gate SET spec_revision=4294967295",
        [],
    )
    .unwrap();
    assert_eq!(
        f.save(&draft(u32::MAX, "cannot wrap")).await.1["code"],
        "revision_exhausted"
    );
}
#[tokio::test]
async fn concurrent_duplicate_keeps_one_selection_snapshot_after_profile_change() {
    let f = Fixture::start().await;
    let mut first = submit(" selected  ");
    first["selection"] =
        json!({"configuration":{"agent_id":"pi","model":null,"options":{}},"profile_id":null});
    let (a, b) = tokio::join!(f.post("/turns", &first), f.post("/turns", &first));
    let mut statuses = [a.0, b.0];
    statuses.sort();
    assert_eq!(statuses, [200, 202]);
    assert_eq!(a.1, b.1);
    assert_eq!(a.1["user_text"], " selected  ");
    f.post(
        "/turns/cancel",
        &json!({"request_id":uid(),"expected_turn_id":a.1["turn_id"]}),
    )
    .await;
    f.mission
        .lock()
        .unwrap()
        .leader_selection
        .configuration
        .agent_id = "codex".into();
    let (_, inherited) = f.post("/turns", &submit(" inherited ")).await;
    assert_eq!(inherited["selection"], first["selection"]);
    assert_eq!(
        f.get("/conversation").await["default_selection"],
        first["selection"]
    );
}
