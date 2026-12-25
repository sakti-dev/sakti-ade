//! Isolated router + SQLite + actual RunPort boundary, with local Git plumbing only.
#[allow(
    dead_code,
    reason = "Standalone Specify fixture mounts only selected Build APIs"
)]
#[expect(
    unused_imports,
    reason = "Build exports its router, but this fixture serves only Specify routes"
)]
#[path = "../src/missions/build/mod.rs"]
mod builds;
#[allow(
    dead_code,
    reason = "Standalone service uses one Host connection policy"
)]
#[path = "../src/db/shared.rs"]
mod db;
#[allow(dead_code, reason = "Standalone tests mount selected Host modules")]
#[path = "../src/missions/contract/mod.rs"]
mod lifecycle_contract;
#[allow(dead_code, reason = "Only registered checkout verification is needed")]
#[path = "../src/projects/mod.rs"]
mod projects;
#[allow(
    dead_code,
    reason = "this standalone Specify fixture does not wire Host Leader ports"
)]
#[path = "../src/missions/specify/mod.rs"]
mod specify;
use reqwest::{Client, Method};
use reylo::sqlx::{
    self, SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use sakti_protocol::{LeaderAttemptStatus, Mission};
use sakti_runtime_contract::{
    DispatchState, RunCompletion, RunErrorCode, RunEvent, RunFailure, RunPort, RunPurpose,
    RunRequest,
};
use serde_json::{Value, json};
use specify::{Ports, Specify};
use std::{
    fs,
    path::{Path, PathBuf},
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
    validation_pause: Mutex<Option<Arc<Notify>>>,
    validating: Notify,
    finish_late: Notify,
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
                        "late" => {
                            tx.send(RunEvent::TextDelta("partial".into()))
                                .await
                                .unwrap();
                            peer.finish_late.notified().await;
                            tx.send(RunEvent::TextDelta(" reply".into())).await.unwrap();
                        }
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
        let database = root.join("host.sqlite3");
        fs::File::create_new(&database).unwrap();
        db::migrate::prepare(&database).await.unwrap();
        let conn = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(database)
                    .foreign_keys(true),
            )
            .await
            .unwrap();
        sqlx::raw_sql(
            "INSERT INTO mission_proposals(proposal_id, origin_id, current_revision)
             VALUES('proposal','origin',1);
             INSERT INTO mission_revisions VALUES('proposal',1,'{}','[]');",
        )
        .execute(&conn)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO mission_approvals (mission_id, proposal_id, revision, conversation_id, brief_json, selection_json)
             VALUES(?1,'proposal',1,?2,?3,?4)",
        )
        .bind(&m.mission_id)
        .bind(&m.conversation_id)
        .bind(serde_json::to_string(&m.brief).unwrap())
        .bind(serde_json::to_string(&m.leader_selection).unwrap())
        .execute(&conn)
        .await
        .unwrap();
        for (ordinal, project) in m.projects.iter().enumerate() {
            sqlx::query("INSERT INTO mission_members VALUES(?,?,?,?)")
                .bind(&m.mission_id)
                .bind(i64::try_from(ordinal).unwrap())
                .bind(&project.project_id)
                .bind(serde_json::to_string(project).unwrap())
                .execute(&conn)
                .await
                .unwrap();
        }
        conn.close().await;
        let id = m.mission_id.clone();
        let m = Arc::new(Mutex::new(m));
        let m2 = m.clone();
        let peer = Arc::new(Peer::default());
        let validation = peer.clone();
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
            validate_agent: Arc::new(move |s| {
                let peer = validation.clone();
                Box::pin(async move {
                    let pause = peer.validation_pause.lock().unwrap().take();
                    if let Some(release) = pause {
                        peer.validating.notify_one();
                        release.notified().await;
                    }
                    match s.configuration.agent_id.as_str() {
                        "codex" | "pi" | "mistral-vibe" => Ok(s),
                        "unavailable" => Err("agent_unavailable".into()),
                        _ => Err("unknown_agent".into()),
                    }
                })
            }),
            graph: |db, mission, build| {
                Box::pin(async move {
                    let raw: String = sqlx::query_scalar(
                        "SELECT graph FROM slice_generations JOIN build_authorizations USING(build_id)
                         WHERE mission_id=? AND build_id=?",
                    )
                    .bind(mission)
                    .bind(build)
                    .fetch_one(db)
                    .await?;
                    Ok(serde_json::from_str(&raw).unwrap())
                })
            },
            build_preparation: Arc::new(|_| Box::pin(async { Ok(None) })),
            run: peer.port(),
        };
        let service = specify::open(&root, ports.clone()).await.unwrap();
        let (base, server) = Self::serve(&service, &id).await;
        Self {
            root,
            mission: m,
            peer,
            ports,
            service,
            base,
            server,
            client: Client::new(),
        }
    }
    async fn serve(service: &Specify, id: &str) -> (String, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = specify::router(service.clone());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (format!("http://{addr}/v1/missions/{id}"), server)
    }
    async fn db(&self) -> SqlitePool {
        SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(self.root.join("host.sqlite3"))
                    .create_if_missing(true),
            )
            .await
            .unwrap()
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
        assert_eq!(s, 200, "{path}: {v}");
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
async fn stop_cancels_the_kickoff_behind_its_displayed_turn() {
    let f = Fixture::start().await;
    let mission = f.mission.lock().unwrap().clone();
    let id = &mission.leader_attempt.attempt_id;
    let db = f.db().await;
    sqlx::query(
        "INSERT INTO specify_turns(turn_id,mission_id,request_id,prompt,selection,revision_at_submit,state)
         VALUES(?1,?2,?1,'kickoff',?3,0,'queued')",
    )
    .bind(id)
    .bind(&mission.mission_id)
    .bind(serde_json::to_string(&mission.leader_selection).unwrap())
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO specify_operations VALUES(?1,?2,'turn','{\"source\":\"kickoff\"}',?1)",
    )
    .bind(id)
    .bind(&mission.mission_id)
    .execute(&db)
    .await
    .unwrap();
    db.close().await;
    f.mission.lock().unwrap().leader_attempt.status = LeaderAttemptStatus::Running;
    let cancel = json!({"request_id":uid(),"expected_turn_id":mission.conversation_id});
    let settle_legacy_wrapper = async {
        f.wait_turn(&mission.conversation_id, "cancelled", None)
            .await;
        f.mission.lock().unwrap().leader_attempt.status = LeaderAttemptStatus::Interrupted;
    };
    let ((status, turn), ()) =
        tokio::join!(f.post("/turns/cancel", &cancel), settle_legacy_wrapper);
    assert_eq!(status, 200);
    assert_eq!(turn["origin"], "approval");
    assert_eq!(turn["turn_id"], mission.conversation_id);
    assert_eq!(turn["status"], "cancelled");
    assert_eq!(f.get("/conversation").await["turns"], json!([turn]));
    assert_eq!(f.post("/turns/cancel", &cancel).await, (200, turn));
    assert_eq!(f.post("/turns", &submit("follow-up")).await.0, 202);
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
    {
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
    }
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT dispatch_evidence FROM specify_turns WHERE prompt='preflight'",
        )
        .fetch_one(&f.db().await)
        .await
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
            .build_preview_revision(m.clone(), 1)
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
    let _reopened = specify::open(&f.root, f.ports.clone()).await.unwrap();
    assert_eq!(
        fs::read_to_string(&dest).unwrap(),
        v["content"]["markdown"].as_str().unwrap()
    );
    assert!(appendix.is_file());
    let outside = f.root.join("untouched.md");
    fs::write(&outside, "not a specification").unwrap();
    fs::remove_file(&dest).unwrap();
    std::os::unix::fs::symlink(&outside, &dest).unwrap();
    let _repair = specify::open(&f.root, f.ports.clone()).await.unwrap();
    assert_eq!(fs::read_to_string(&outside).unwrap(), "not a specification");
    assert!(
        !fs::symlink_metadata(&dest)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    sqlx::query("UPDATE mission_delivery_gate SET build_id=? WHERE mission_id=?")
        .bind(uid())
        .bind(m)
        .execute(&f.db().await)
        .await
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
    sqlx::query("UPDATE specify_turns SET state='running',reply='before crash' WHERE turn_id=?")
        .bind(t["turn_id"].as_str().unwrap())
        .execute(&f.db().await)
        .await
        .unwrap();
    // No live old process; imitate crash after persistence but before terminal commit.
    let _recovered = specify::open(&f.root, f.ports.clone()).await.unwrap();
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
    let restarted = specify::open(&f.root, f.ports.clone()).await.unwrap();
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

impl Fixture {
    async fn pin(&self) -> Value {
        let body = draft(0, "Keep the signed API stable");
        assert_eq!(self.save(&body).await.0, 201);
        let (status, revision) = self.post(APPROVE, &approval(1)).await;
        assert_eq!(status, 200);
        revision
    }

    // Mirror the atomic authorization boundary. Leave the Mission port's
    // earlier Specify phase stale throughout; only the persisted ledger counts.
    async fn authorize(&self, build: &str, revision: &Value) {
        let db = self.db().await;
        let mut tx = db.begin().await.unwrap();
        let mid = revision["mission_id"].as_str().unwrap();
        sqlx::query("UPDATE mission_delivery_gate SET build_id=? WHERE mission_id=?")
            .bind(build)
            .bind(mid)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("INSERT INTO build_authorizations(build_id,mission_id,revision,specification,state,error) VALUES(?,?,1,?,'ready',NULL)")
            .bind(build)
            .bind(mid)
            .bind(revision.to_string())
            .execute(&mut *tx)
            .await
            .unwrap();
        for (project, pin) in [(API, "c"), (DESKTOP, "d")] {
            sqlx::query(
                "INSERT INTO build_members(build_id,project_id,base_branch,base_commit,branch,
                 location,directory_id,path,state)
                 VALUES(?,?,'refs/heads/main',?,'mission','{}','dir','/private','ready')",
            )
            .bind(build)
            .bind(project)
            .bind(pin.repeat(40))
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        let graph = json!({"slices":[{
            "id":"api", "project_id":API, "title":"Check signatures",
            "objective":"Keep signatures compatible", "depends_on":[]
        }]});
        sqlx::query("INSERT INTO slice_generations VALUES(?,?,'ready',NULL,?)")
            .bind(build)
            .bind(uid())
            .bind(graph.to_string())
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        db.close().await;
    }

    async fn verifying(&self, build: &str) {
        let db = self.db().await;
        let mut tx = db.begin().await.unwrap();
        let review = uid();
        sqlx::query(
            "INSERT INTO lifecycle_state(build_id,phase,round,version,review_id)
             VALUES(?,'verify',2,3,?)",
        )
        .bind(build)
        .bind(&review)
        .execute(&mut *tx)
        .await
        .unwrap();
        let previous = json!({"verdict":"findings","findings":[{
            "project_id":API,"summary":"Header mismatch","evidence":"missing signature"
        }]});
        sqlx::query("INSERT INTO lifecycle_reviews VALUES(?,?,1,'{}',?)")
            .bind(uid())
            .bind(build)
            .bind(previous.to_string())
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("INSERT INTO lifecycle_reviews VALUES(?,?,2,'private review evidence',NULL)")
            .bind(&review)
            .bind(build)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        db.close().await;
    }

    async fn passed(&self) {
        let db = self.db().await;
        let mut tx = db.begin().await.unwrap();
        sqlx::query("UPDATE lifecycle_reviews SET verdict_json=? WHERE round=2")
            .bind(json!({"verdict":"passed","summary":"accepted"}).to_string())
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("UPDATE lifecycle_state SET phase='in_review',version=4")
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        db.close().await;
    }

    async fn during_validation(&self, q: &Value, transition: impl AsyncFnOnce()) -> (u16, Value) {
        let release = Arc::new(Notify::new());
        *self.peer.validation_pause.lock().unwrap() = Some(release.clone());
        let (result, ()) = tokio::join!(self.post("/turns", q), async {
            tokio::time::timeout(Duration::from_secs(4), self.peer.validating.notified())
                .await
                .unwrap();
            transition().await;
            release.notify_one();
        });
        result
    }

    async fn restart(&mut self) {
        self.server.abort();
        self.service = specify::open(&self.root, self.ports.clone()).await.unwrap();
        let mid = self.mission.lock().unwrap().mission_id.clone();
        (self.base, self.server) = Self::serve(&self.service, &mid).await;
    }
}

#[tokio::test]
async fn leader_feedback_crosses_authorization_and_verify_without_editing_the_build() {
    let mut f = Fixture::start().await;
    let pinned = f.pin().await;
    let build = uid();
    let mut first = submit("  Preserve these bytes.\n");
    first["selection"] = json!({
        "configuration":{"agent_id":"pi","model":"test/model","options":{}},
        "profile_id":uid()
    });
    let (status, queued) = f
        .during_validation(&first, async || f.authorize(&build, &pinned).await)
        .await;
    assert_eq!(status, 202);
    assert_eq!(f.get("/conversation").await["can_message_leader"], true);
    assert_eq!(
        f.post("/turns", &submit("other")).await.1["code"],
        "conversation_busy"
    );
    assert_eq!(f.save(&draft(1, "replacement")).await.0, 409);
    assert_eq!(f.post(APPROVE, &approval(1)).await.0, 409);
    f.restart().await;
    f.service
        .install_tools(Arc::new(|_, _, _, _| panic!("draft tools after Build")))
        .unwrap();
    let (stop, driver) = f.pump();
    let first_id = queued["turn_id"].as_str().unwrap();
    let finished = f
        .wait_turn(
            first_id,
            "completed",
            Some("reply:  Preserve these bytes.\n"),
        )
        .await;
    assert_eq!(f.post("/turns", &first).await, (200, finished.clone()));

    f.verifying(&build).await;
    let feedback = submit("late");
    let (a, b) = tokio::join!(f.post("/turns", &feedback), f.post("/turns", &feedback));
    let mut statuses = [a.0, b.0];
    statuses.sort();
    assert_eq!(statuses, [200, 202]);
    assert_eq!(a.1["turn_id"], b.1["turn_id"]);
    let id = a.1["turn_id"].as_str().unwrap();
    let partial = f.wait_turn(id, "running", Some("partial")).await;
    assert_eq!(partial["selection"], first["selection"]);
    assert_eq!(f.get("/conversation").await["can_message_leader"], true);
    assert_eq!(
        f.post("/turns", &submit("racer")).await.1["code"],
        "conversation_busy"
    );

    f.passed().await;
    assert_eq!(f.get("/conversation").await["can_message_leader"], true);
    assert_eq!(
        f.post("/turns", &submit("another turn")).await.1["code"],
        "conversation_busy"
    );
    f.peer.finish_late.notify_one();
    let last = f.wait_turn(id, "completed", Some("partial reply")).await;
    stop.send_replace(true);
    driver.await.unwrap().unwrap();
    let db = f.db().await;
    let protected: (String, String, String, String, String, u32) = sqlx::query_as(
        "SELECT b.specification,p.base_commit,g.graph,s.phase,r.verdict_json,s.version
         FROM build_authorizations b JOIN build_members p USING(build_id)
         JOIN slice_generations g USING(build_id) JOIN lifecycle_state s USING(build_id)
         JOIN lifecycle_reviews r USING(build_id,round,review_id)
         WHERE b.build_id=? AND p.project_id=?",
    )
    .bind(&build)
    .bind(API)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(serde_json::from_str::<Value>(&protected.0).unwrap(), pinned);
    assert_eq!(protected.1, "c".repeat(40));
    assert!(protected.2.contains("Check signatures"));
    assert_eq!(protected.3, "in_review");
    assert!(protected.4.contains("accepted"));
    assert_eq!(protected.5, 4);
    assert_eq!(f.get("/specification").await["current"], pinned);
    sqlx::query(
        "INSERT INTO lifecycle_merged_projects
         SELECT build_id,?1,review_id,'refs/heads/main',?2,?3 FROM lifecycle_state",
    )
    .bind(API)
    .bind("e".repeat(40))
    .bind("f".repeat(40))
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("UPDATE lifecycle_state SET phase='done',version=5")
        .execute(&db)
        .await
        .unwrap();
    db.close().await;
    f.restart().await;
    f.service
        .install_adjustments(Arc::new(|_, _, _| panic!("adjustment grant after Done")))
        .unwrap();
    let c = f.get("/conversation").await;
    assert_eq!(c["can_message_leader"], true);
    assert_eq!(c["turns"].as_array().unwrap().len(), 3);
    assert_eq!(c["turns"][1], finished);
    assert_eq!(c["turns"][2], last);
    assert_eq!(f.post("/turns", &feedback).await, (200, last));
    let (stop, driver) = f.pump();
    let (status, recap) = f.post("/turns", &submit("What shipped?")).await;
    assert_eq!(status, 202);
    f.wait_turn(
        recap["turn_id"].as_str().unwrap(),
        "completed",
        Some("reply:What shipped?"),
    )
    .await;
    stop.send_replace(true);
    driver.await.unwrap().unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT phase FROM lifecycle_state")
            .fetch_one(&f.db().await)
            .await
            .unwrap(),
        "done"
    );
    let mut changed = feedback.clone();
    changed["text"] = json!("different");
    assert_eq!(
        f.post("/turns", &changed).await.1["code"],
        "request_id_conflict"
    );
    let calls = f.peer.calls.lock().unwrap();
    assert_eq!(calls.len(), 3);
    assert!(calls[2].instructions.contains("This Mission is complete."));
    assert!(calls[2].instructions.contains("Confirmed merge results"));
    assert!(calls[2].instructions.contains(&"f".repeat(40)));
    assert_eq!(calls[0].attempt_id, first_id);
    assert_eq!(calls[0].prompt, "  Preserve these bytes.\n");
    assert!(calls[0].instructions.contains("\"phase\":\"build\""));
    assert_eq!(calls[1].attempt_id, id);
    assert_eq!(calls[1].prompt, "late");
    assert!(calls[1].instructions.contains("\"phase\":\"verify\""));
    assert!(calls[1].instructions.contains("\"round\":2"));
    assert!(calls[1].instructions.contains("Header mismatch"));
    assert_eq!(calls[1].history.last().unwrap().user, calls[0].prompt);
    assert_eq!(
        calls[1].history.last().unwrap().assistant,
        "reply:  Preserve these bytes.\n"
    );
    for call in &calls[..2] {
        assert_eq!(call.purpose, RunPurpose::Specify);
        assert_eq!(
            call.selection.configuration.model.as_deref(),
            Some("test/model")
        );
        assert!(call.instructions.contains(&build));
        assert!(call.instructions.contains("Keep the signed API stable"));
        assert!(call.instructions.contains(&"c".repeat(40)));
        assert!(!call.instructions.contains(&"a".repeat(40)));
        assert!(call.instructions.contains("Check signatures"));
        assert!(!call.instructions.contains("private review evidence"));
        assert!(!call.instructions.contains("/private"));
    }
}

#[tokio::test]
async fn verify_completion_before_acceptance_keeps_the_same_leader_conversation() {
    let f = Fixture::start().await;
    let peer = f.peer.clone();
    f.service
        .install_adjustments(Arc::new(move |db, _, turn| {
            let peer = peer.clone();
            Box::pin(async move {
                let admitted_phase: String = sqlx::query_scalar(
                    "SELECT phase FROM leader_adjustment_messages WHERE turn_id=?",
                )
                .bind(&turn.turn_id)
                .fetch_one(db)
                .await?;
                assert_eq!(admitted_phase, "in_review");
                Ok(Some(peer.port()))
            })
        }))
        .unwrap();
    let build = uid();
    f.authorize(&build, &f.pin().await).await;
    f.verifying(&build).await;
    let q = submit("Please fix the export path before merging.");
    let (status, accepted) = f.during_validation(&q, async || f.passed().await).await;
    assert_eq!(status, 202);
    let chat = f.get("/conversation").await;
    assert_eq!(chat["turns"][1], accepted);
    assert_eq!(chat["can_message_leader"], true);
    assert_eq!(f.post("/turns", &q).await, (200, accepted.clone()));
    let (stop, driver) = f.pump();
    f.wait_turn(accepted["turn_id"].as_str().unwrap(), "completed", None)
        .await;
    stop.send_replace(true);
    driver.await.unwrap().unwrap();
    let calls = f.peer.calls.lock().unwrap();
    assert!(
        calls[0]
            .instructions
            .contains("explicitly requests an implementation change")
    );
}

#[tokio::test]
async fn interrupted_delivery_keeps_partial_and_queued_feedback_finishes_after_verify() {
    let mut f = Fixture::start().await;
    let build = uid();
    f.authorize(&build, &f.pin().await).await;
    f.verifying(&build).await;
    let held = submit("hold");
    let (_, queued) = f.post("/turns", &held).await;
    let id = queued["turn_id"].as_str().unwrap();
    let (_stop, driver) = f.pump();
    f.wait_turn(id, "running", Some("durable partial")).await;
    driver.abort();
    assert!(driver.await.unwrap_err().is_cancelled());
    f.restart().await;
    let interrupted = f
        .wait_turn(id, "interrupted", Some("durable partial"))
        .await;
    assert_eq!(f.post("/turns", &held).await, (200, interrupted));

    let q = submit("queued before completion");
    let (status, queued) = f.post("/turns", &q).await;
    assert_eq!(status, 202);
    f.passed().await;
    f.restart().await;
    let (stop, driver) = f.pump();
    f.wait_turn(
        queued["turn_id"].as_str().unwrap(),
        "completed",
        Some("reply:queued before completion"),
    )
    .await;
    stop.send_replace(true);
    driver.await.unwrap().unwrap();
    let calls = f.peer.calls.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert!(calls[1].instructions.contains("\"phase\":\"in_review\""));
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
            sqlx::query_scalar::<_, u32>(sqlx::AssertSqlSafe(format!(
                "SELECT count(*) FROM {table}"
            )))
            .fetch_one(&f.db().await)
            .await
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
    let conn = f.db().await;
    sqlx::raw_sql("CREATE TRIGGER forbid_gate BEFORE INSERT ON mission_delivery_gate BEGIN SELECT RAISE(ABORT,'rollback'); END;")
        .execute(&conn)
        .await
        .unwrap();
    let q = draft(0, "original");
    assert_eq!(f.save(&q).await.0, 503);
    for table in [
        "specify_revisions",
        "specify_operations",
        "mission_delivery_gate",
    ] {
        assert_eq!(
            sqlx::query_scalar::<_, u32>(sqlx::AssertSqlSafe(format!(
                "SELECT COUNT(*) FROM {table}"
            )))
            .fetch_one(&conn)
            .await
            .unwrap(),
            0
        );
    }
    sqlx::raw_sql("DROP TRIGGER forbid_gate")
        .execute(&conn)
        .await
        .unwrap();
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
    sqlx::query("UPDATE mission_delivery_gate SET spec_revision=4294967295")
        .execute(&conn)
        .await
        .unwrap();
    conn.close().await;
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

const API: &str = "33333333-3333-4333-8333-333333333333";
const DESKTOP: &str = "44444444-4444-4444-8444-444444444444";
const DOC: &str = "docs/plan [v1].md";
const PUT_REFS: &str = "/specification/referenced-revision";
const APPROVE: &str = "/specification/approval";

fn git(repo: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .arg("-C")
        .arg(repo)
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout)
        .unwrap()
        .trim_end()
        .to_owned()
}

fn sha(text: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

fn note(id: &str, text: &str) -> Value {
    json!({
        "id":id, "source":{"kind":"mission","name":"shared.md"},
        "purpose":"context","audience_project_ids":[],
        "input":{"kind":"text","text":text}
    })
}

fn file(project: &str, path: &str, input: Value) -> Value {
    json!({
        "id":"z-api", "source":{"kind":"project","project_id":project,"path":path},
        "purpose":"acceptance_criteria","audience_project_ids":[],"input":input
    })
}

fn referenced(n: u32, items: Vec<Value>) -> Value {
    let mut q = draft(n, "Short summary.");
    q["references"] = Value::Array(items);
    q
}

impl Fixture {
    async fn repo(&self, id: &str, text: &str) -> (PathBuf, String) {
        let repo = self.root.join(id);
        fs::create_dir_all(repo.join("docs")).unwrap();
        let repo = repo.canonicalize().unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        fs::write(repo.join(DOC), text).unwrap();
        std::os::unix::fs::symlink(DOC, repo.join("link.md")).unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-qm", "first"]);
        let commit = git(&repo, &["rev-parse", "HEAD"]);
        let db = self.db().await;
        sqlx::query(
            "INSERT INTO projects(project_id,name,root_path,common_dir) VALUES(?,'Fixture',?,?)",
        )
        .bind(id)
        .bind(repo.to_str().unwrap())
        .bind(repo.join(".git").to_str().unwrap())
        .execute(&db)
        .await
        .unwrap();
        db.close().await;
        (repo, commit)
    }

    async fn put_refs(&self, q: &Value) -> (u16, Value) {
        self.http(Method::PUT, PUT_REFS, Some(q)).await
    }

    async fn preview(&self, n: u32) -> Value {
        self.get(&format!("/specification/revisions/{n}/references"))
            .await
    }
}

#[tokio::test]
async fn referenced_preview_and_approval_use_the_pinned_bytes_after_restart() {
    let mut f = Fixture::start().await;
    let committed = "Exact criteria.\r\nKeep tabs:\t✓\r\n";
    let working = "Untracked desktop design.\n\n";
    let shared = "  Shared context, no final newline";
    let (api, pin) = f.repo(API, committed).await;
    let (desktop, _) = f.repo(DESKTOP, "not selected").await;
    fs::write(api.join(DOC), "later commit").unwrap();
    git(&api, &["commit", "-qam", "second"]);
    fs::write(api.join(DOC), "dirty checkout").unwrap();
    fs::write(desktop.join("docs/new.md"), working).unwrap();
    let criteria = file(API, DOC, json!({"kind":"git","commit":pin}));
    let mut plan = file(DESKTOP, "docs/new.md", json!({"kind":"worktree"}));
    plan["id"] = json!("a-plan");
    plan["purpose"] = json!("implementation_plan");
    plan["audience_project_ids"] = json!([API]);
    let q = referenced(0, vec![criteria, plan, note("shared_1", shared)]);
    let (status, saved) = f.put_refs(&q).await;
    assert_eq!(status, 201, "{saved}");
    assert_eq!(
        saved["specification"],
        f.get("/specification/revisions/1").await
    );
    assert_eq!(
        f.get("/specification").await["approved_revision"],
        Value::Null
    );
    let preview = f.preview(1).await;
    assert_eq!(preview, json!({"references":saved["references"]}));
    assert_eq!(saved["references"].as_array().unwrap().len(), 3);
    assert_eq!(fs::read_to_string(api.join(DOC)).unwrap(), "dirty checkout");
    assert_eq!(
        fs::read_to_string(desktop.join("docs/new.md")).unwrap(),
        working
    );
    let id = f.mission.lock().unwrap().mission_id.clone();
    for (ordinal, text) in [committed, working, shared].into_iter().enumerate() {
        let original = &q["references"][ordinal];
        let version = if ordinal == 0 {
            json!({"kind":"git","commit":pin})
        } else {
            json!({"kind":"snapshot","sha256":sha(text)})
        };
        let mut metadata = json!({
            "id":original["id"],"source":original["source"],"purpose":original["purpose"],
            "audience_project_ids":original["audience_project_ids"],"version":version
        });
        let (reference_id, raw, content, digest): (String, String, String, String) =
            sqlx::query_as(
                "SELECT reference_id,metadata_json,content,sha256 FROM specify_revision_references
             WHERE mission_id=? AND revision=1 AND ordinal=?",
            )
            .bind(&id)
            .bind(ordinal as i64)
            .fetch_one(&f.db().await)
            .await
            .unwrap();
        assert_eq!(original["id"], reference_id);
        assert_eq!(serde_json::from_str::<Value>(&raw).unwrap(), metadata);
        assert_eq!(content, text);
        assert_eq!(digest, sha(text));
        metadata["text"] = json!(text);
        assert_eq!(saved["references"][ordinal], metadata);
    }
    // Remove even the Git object stores. No replay, preview or approval may
    // revalidate an on-disk source or use the present working copy as fallback.
    fs::remove_dir_all(api).unwrap();
    fs::remove_dir_all(desktop).unwrap();
    f.server.abort();
    f.service = specify::open(&f.root, f.ports.clone()).await.unwrap();
    (f.base, f.server) = Fixture::serve(&f.service, &id).await;
    assert_eq!(f.preview(1).await, preview);
    assert_eq!(f.put_refs(&q).await, (200, saved.clone()));
    let mut changed = q.clone();
    changed["references"][0]["source"]["path"] = json!("other.md");
    assert_eq!(f.put_refs(&changed).await.1["code"], "request_id_conflict");
    changed = q.clone();
    changed.as_object_mut().unwrap().remove("references");
    assert_eq!(f.save(&changed).await.1["code"], "request_id_conflict");
    let proof = approval(1);
    assert_eq!(
        f.post(APPROVE, &proof).await,
        (200, saved["specification"].clone())
    );
    assert_eq!(f.save(&draft(1, "Markdown edit")).await.0, 201);
    assert_eq!(f.preview(2).await, preview);
    assert_eq!(
        f.post(APPROVE, &approval(1)).await.1["code"],
        "specification_conflict"
    );
    assert_eq!(f.post(APPROVE, &proof).await.1, saved["specification"]);
    assert_eq!(f.put_refs(&q).await, (200, saved));
    assert_eq!(f.put_refs(&referenced(1, vec![])).await.0, 409);
    assert_eq!(f.put_refs(&referenced(2, vec![])).await.0, 201);
    assert_eq!(f.preview(3).await, json!({"references":[]}));
    assert_eq!(f.save(&draft(3, "Still clear")).await.0, 201);
    assert_eq!(f.preview(4).await, json!({"references":[]}));
    assert_eq!(f.preview(1).await, preview);
    assert_eq!(f.get("/specification").await["approved_revision"], 1);
}

#[tokio::test]
async fn leader_drafts_inherit_without_approval_or_new_authority() {
    let f = Fixture::start().await;
    let q = referenced(0, vec![note("criteria", "Only evidence.")]);
    let (first, second) = tokio::join!(f.put_refs(&q), f.put_refs(&q));
    assert!(matches!((first.0, second.0), (201, 200) | (200, 201)));
    assert_eq!(first.1, second.1);
    *f.peer.candidate.lock().unwrap() = Some(r#"{"markdown":"updated","projects":[]}"#.into());
    let (stop, driver) = f.pump();
    let (_, turn) = f.post("/turns", &submit("revise")).await;
    f.wait_turn(turn["turn_id"].as_str().unwrap(), "completed", None)
        .await;
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let current = f.get("/specification").await;
            if current["current"]["revision"] == 2 {
                assert_eq!(current["current"]["origin"], "leader");
                assert_eq!(current["approved_revision"], Value::Null);
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(f.preview(2).await, f.preview(1).await);
    stop.send_replace(true);
    driver.await.unwrap().unwrap();
}

#[tokio::test]
async fn rejects_wrong_scope_unsafe_paths_nonregular_bytes_and_noncommit_inputs() {
    let f = Fixture::start().await;
    let (api, commit) = f.repo(API, "in scope").await;
    let other = uid();
    let (_, foreign_commit) = f.repo(&other, "outside mission").await;
    let worktree = json!({"kind":"worktree"});
    let git_input = json!({"kind":"git","commit":commit});
    let outside = f.root.join("outside.md");
    fs::write(&outside, "must not be read").unwrap();
    std::os::unix::fs::symlink(&f.root, api.join("escape")).unwrap();
    fs::hard_link(&outside, api.join("alias.md")).unwrap();
    for path in [
        ".env.local",
        "docs/credentials.json",
        "docs/KEY.PEM",
        "docs/config.yml",
    ] {
        fs::write(api.join(path), "ordinary text").unwrap();
    }
    fs::write(api.join("binary"), [0xff, 0xfe]).unwrap();
    fs::write(api.join("nul"), b"valid\0utf8").unwrap();
    fs::write(api.join("big"), "x".repeat(16 * 1024 + 1)).unwrap();
    git(&api, &["add", "--", "binary", "nul", "big"]);
    git(&api, &["commit", "-qm", "binary and oversized"]);
    let bad_files = json!({"kind":"git","commit":git(&api, &["rev-parse","HEAD"])});
    for path in [
        "../outside.md",
        outside.to_str().unwrap(),
        "./docs/plan [v1].md",
        "docs//plan [v1].md",
        "docs/../docs/plan [v1].md",
        ".git/HEAD",
        "docs\\test",
        "bad\npath",
        ".env.local",
        "docs/credentials.json",
        "docs/KEY.PEM",
        "docs/config.yml",
        "escape/outside.md",
        "link.md",
        "alias.md",
        "docs",
        "missing",
        "binary",
        "nul",
    ] {
        let q = referenced(0, vec![file(API, path, worktree.clone())]);
        assert_eq!(f.put_refs(&q).await.0, 400, "{path}");
    }
    let blob_id = git(&api, &["hash-object", DOC]);
    for input in [
        file(&other, DOC, worktree.clone()),
        file(API, DOC, json!({"kind":"git","commit":foreign_commit})),
        file(API, DOC, json!({"kind":"git","commit":blob_id})),
        file(API, DOC, json!({"kind":"git","commit":"HEAD"})),
        file(API, DOC, json!({"kind":"git","commit":&commit[..8]})),
        file(API, "link.md", git_input.clone()),
        file(API, "docs/*", git_input),
        file(API, "binary", bad_files.clone()),
        file(API, "nul", bad_files.clone()),
        file(API, DOC, json!({"kind":"text","text":"spoof"})),
    ] {
        let q = referenced(0, vec![note("valid", "ok"), input]);
        assert_eq!(f.put_refs(&q).await.0, 400, "{q}");
    }
    for input in [worktree.clone(), bad_files] {
        let q = referenced(0, vec![file(API, "big", input)]);
        assert_eq!(f.put_refs(&q).await.0, 413);
    }
    let mut wrong = file(API, DOC, worktree.clone());
    wrong["audience_project_ids"] = json!([DESKTOP]); // criteria always global
    assert_eq!(f.put_refs(&referenced(0, vec![wrong])).await.0, 400);
    sqlx::query("UPDATE projects SET common_dir=? WHERE project_id=?")
        .bind(f.root.to_str().unwrap())
        .bind(API)
        .execute(&f.db().await)
        .await
        .unwrap();
    let q = referenced(0, vec![file(API, DOC, worktree)]);
    assert_eq!(f.put_refs(&q).await.0, 400);
    assert_eq!(f.get("/specification").await["current"], Value::Null);
}

#[tokio::test]
async fn attachment_errors_identify_only_a_safe_singleton_and_never_consume_the_request() {
    let f = Fixture::start().await;
    let (api, _) = f.repo(API, "NOT_FOR_ERRORS").await;
    let absolute = api.join(DOC);
    let worktree = json!({"kind":"worktree"});
    for path in [absolute.to_str().unwrap(), "missing.md"] {
        let q = referenced(0, vec![file(API, path, worktree.clone())]);
        assert_eq!(
            f.put_refs(&q).await,
            (
                400,
                json!({"code":"invalid_request","reason":"reference_invalid_or_unreadable",
                       "reference_id":"z-api"})
            )
        );
    }
    for selections in [
        vec![note("/private/NOT_FOR_ERRORS", "hidden")],
        vec![note(&"a".repeat(65), "hidden")],
        vec![note("first", "ok"), note("second", "NOT_FOR_ERRORS\0")],
    ] {
        assert_eq!(
            f.put_refs(&referenced(0, selections)).await,
            (
                400,
                json!({"code":"invalid_request","reason":"reference_batch_invalid_or_unreadable"})
            )
        );
    }
    let pair = vec![
        note("left", &"x".repeat(16 * 1024)),
        note("right", &"\n".repeat(8192)),
    ];
    assert_eq!(
        f.put_refs(&referenced(0, pair)).await,
        (
            413,
            json!({"code":"request_too_large","reason":"reference_batch_budget_exceeded"})
        )
    );
    let mut q = referenced(0, vec![note("criteria_1", &"x".repeat(16 * 1024 + 1))]);
    assert_eq!(
        f.put_refs(&q).await,
        (
            413,
            json!({"code":"request_too_large","reason":"reference_budget_exceeded",
                   "reference_id":"criteria_1"})
        )
    );
    assert_eq!(f.get("/specification").await["current"], Value::Null);
    q["references"][0]["input"]["text"] = json!("fit");
    let (status, saved) = f.put_refs(&q).await;
    assert_eq!(status, 201);
    assert_eq!(saved["references"][0]["text"], "fit");
    assert!(saved.get("reason").is_none());
    assert_eq!(f.put_refs(&q).await, (200, saved));
    q["references"][0]["input"]["text"] = json!("changed");
    assert_eq!(
        f.put_refs(&q).await,
        (409, json!({"code":"request_id_conflict"}))
    );
    q["request_id"] = json!(uid());
    let (status, stale) = f.put_refs(&q).await;
    assert_eq!(status, 409);
    assert_eq!(stale["code"], "specification_conflict");
    assert_eq!(stale["specification"]["current"]["revision"], 1);
    assert!(stale.get("reason").is_none());
    assert_eq!(
        f.get("/specification").await["approved_revision"],
        Value::Null
    );
}

#[tokio::test]
async fn bounds_apply_to_utf8_and_the_complete_serialized_array() {
    let f = Fixture::start().await;
    let mut wrong = note("ok", "text");
    for (key, v) in [
        ("audience_project_ids", json!([uid()])),
        ("audience_project_ids", json!([API, API])),
        ("input", json!({"kind":"worktree"})),
        ("source", json!({"kind":"mission","name":"a/b"})),
        ("source", json!({"kind":"mission","name":"é".repeat(65)})),
        ("source", json!({"kind":"mission","name":".."})),
        (
            "version",
            json!({"kind":"snapshot","sha256":"a".repeat(64)}),
        ),
    ] {
        let mut item = wrong.clone();
        item[key] = v;
        assert_eq!(f.put_refs(&referenced(0, vec![item])).await.0, 400, "{key}");
    }
    for items in [
        vec![note("no.dot", "")],
        vec![note(&"x".repeat(65), "")],
        vec![note("two", "1"), note("two", "2")],
        vec![note("nul", "x\0y")],
    ] {
        assert_eq!(f.put_refs(&referenced(0, items)).await.0, 400);
    }
    for items in [
        (0..9).map(|i| note(&i.to_string(), "x")).collect(),
        vec![note("raw", &"é".repeat(8193))],
        vec![note("escaped", &"\n".repeat(16 * 1024))],
        vec![
            note("a", &"x".repeat(16 * 1024)),
            note("b", &"x".repeat(16 * 1024)),
        ],
    ] {
        assert_eq!(f.put_refs(&referenced(0, items)).await.0, 413);
    }
    let missing = "/specification/revisions/1/references";
    assert_eq!(f.http(Method::GET, missing, None).await.0, 404);
    let bad = "/specification/revisions/01/references";
    assert_eq!(f.http(Method::GET, bad, None).await.0, 400);
    wrong["id"] = json!("_".repeat(64));
    wrong["source"]["name"] = json!("é".repeat(64));
    wrong["input"]["text"] = json!("é".repeat(8192));
    let mut items = vec![wrong];
    items.extend((1..8).map(|i| note(&i.to_string(), "")));
    assert_eq!(f.put_refs(&referenced(0, items)).await.0, 201);
    assert_eq!(
        f.preview(1).await["references"].as_array().unwrap().len(),
        8
    );
}

#[tokio::test]
async fn reference_failure_rolls_back_gate_rows_and_replay_and_corruption_fails_closed() {
    let f = Fixture::start().await;
    let db = f.db().await;
    sqlx::raw_sql(
        "CREATE TRIGGER reject_reference BEFORE INSERT ON specify_revision_references
         WHEN NEW.ordinal=1 BEGIN SELECT RAISE(ABORT,'second row'); END;",
    )
    .execute(&db)
    .await
    .unwrap();
    let q = referenced(0, vec![note("first", "1"), note("second", "2")]);
    let unavailable = (
        503,
        json!({"code":"store_unavailable","reason":"reference_store_unavailable"}),
    );
    assert_eq!(f.put_refs(&q).await, unavailable);
    for table in [
        "specify_operations",
        "mission_delivery_gate",
        "specify_revisions",
        "specify_revision_references",
    ] {
        let count: i64 =
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(count, 0, "partial {table}");
    }
    sqlx::raw_sql("DROP TRIGGER reject_reference")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(f.put_refs(&q).await.0, 201);
    let raw: String =
        sqlx::query_scalar("SELECT metadata_json FROM specify_revision_references WHERE ordinal=0")
            .fetch_one(&db)
            .await
            .unwrap();
    for change in [
        "metadata_json='{}'",
        "metadata_json=json_set(metadata_json,'$.id','wrong')",
        "metadata_json=json_set(metadata_json,'$.unknown',42)",
        "metadata_json=json_set(metadata_json,'$.source.name','../hidden')",
        "metadata_json=json_set(metadata_json,'$.version.sha256',lower(hex(zeroblob(32))))",
        "sha256=lower(hex(zeroblob(32)))",
        "content='replaced'",
        "ordinal=3",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE specify_revision_references SET {change} WHERE reference_id='first'"
        )))
        .execute(&db)
        .await
        .unwrap();
        let path = "/specification/revisions/1/references";
        assert_eq!(f.http(Method::GET, path, None).await.0, 503, "{change}");
        assert_eq!(f.put_refs(&q).await, unavailable);
        assert_eq!(f.post(APPROVE, &approval(1)).await.0, 503);
        assert_eq!(f.save(&draft(1, "don't propagate")).await.0, 503);
        sqlx::query(
            "UPDATE specify_revision_references SET metadata_json=?,sha256=?,content='1',ordinal=0
             WHERE reference_id='first'",
        )
        .bind(&raw)
        .bind(sha("1"))
        .execute(&db)
        .await
        .unwrap();
    }
    db.close().await;
    let state = f.get("/specification").await;
    assert_eq!(state["current"]["revision"], 1);
    assert_eq!(state["approved_revision"], Value::Null);
    assert_eq!(f.post(APPROVE, &approval(1)).await.0, 200);
}

// --- Atomic proposal and orchestration previews ---------------------------------

fn agent(id: &str) -> Value {
    json!({"agent_id":id,"model":"test/model","options":{}})
}

fn todo_step(id: &str) -> Value {
    json!({"kind":"todo","id":id,"title":format!("Checklist {id}")})
}

fn verify_step(id: &str, depends_on: Vec<&str>) -> Value {
    json!({"kind":"verify","id":id,"title":"Verify",
           "depends_on":depends_on,"agent":agent("codex")})
}

fn slice(id: &str, project: &str, depends_on: Vec<&str>) -> Value {
    json!({"kind":"work_slice","id":id,"title":format!("Slice {id}"),"project_id":project,
           "depends_on":depends_on,"agent":agent("pi")})
}

fn freeze(id: &str, summary: &str) -> Value {
    json!({"kind":"contract_freeze","id":id,"title":"Freeze contract","project_id":API,
           "depends_on":[],"agent":agent("pi"),"summary":summary})
}

fn modes() -> Value {
    json!({
        "seq":{"builder":agent("codex"),
               "steps":[todo_step("t1"),todo_step("t2"),verify_step("v",vec!["t2"])]},
        "dag":{"steps":[slice("s1",API,vec![]),slice("s2",API,vec!["s1"]),
                        verify_step("v",vec!["s2"])]},
        "max":{"steps":[freeze("f","Shared API contract"),slice("s1",API,vec!["f"]),
                        slice("s2",API,vec!["f"]),verify_step("v",vec!["s1","s2"])]}
    })
}

fn submit_plan(revision: u32, modes: Value) -> sakti_protocol::SubmitOrchestration {
    serde_json::from_value(json!({"revision":revision,"modes":modes})).unwrap()
}

fn deliverable(
    id: &str,
    title: &str,
    project: &str,
    requires: Vec<&str>,
    reference_ids: Vec<&str>,
) -> Value {
    json!({"id":id,"title":title,"project_id":project,
           "requires":requires,"reference_ids":reference_ids})
}

// The shared builder Mission's inspectable results, in intrinsic dependency order.
fn contract_deliverables() -> Value {
    json!([
        deliverable("callable-builder", "Callable builder", API, vec![], vec![]),
        deliverable(
            "captain-migration",
            "Captain migration",
            API,
            vec!["callable-builder"],
            vec![]
        ),
        deliverable(
            "managed-build-migration",
            "Managed Build migration",
            API,
            vec!["captain-migration"],
            vec![]
        )
    ])
}

// Each Build step names its deliverables in execution order; Verify has no entry.
fn contract_coverage() -> Value {
    json!({
        "seq":{"t1":["callable-builder"],
               "t2":["captain-migration","managed-build-migration"]},
        "dag":{"s1":["callable-builder"],
               "s2":["captain-migration","managed-build-migration"]},
        "max":{"f":["callable-builder"],"s1":["captain-migration"],
               "s2":["managed-build-migration"]}
    })
}

fn contract_modes() -> Value {
    let mut plan = modes();
    plan["max"]["steps"][2]["depends_on"] = json!(["s1"]);
    plan["coverage"] = contract_coverage();
    plan
}

impl Fixture {
    // A running Leader turn is the only writer the Host accepts a save from.
    async fn open_turn(&self, revision: u32) -> sakti_protocol::MissionTurn {
        let mission = self.mission.lock().unwrap().clone();
        let id = uid();
        sqlx::query(
            "INSERT INTO specify_turns(turn_id,mission_id,request_id,prompt,selection,
             revision_at_submit,state) VALUES(?1,?2,?3,'propose',?4,?5,'running')",
        )
        .bind(&id)
        .bind(&mission.mission_id)
        .bind(uid())
        .bind(serde_json::to_string(&mission.leader_selection).unwrap())
        .bind(revision)
        .execute(&self.db().await)
        .await
        .unwrap();
        sakti_protocol::MissionTurn {
            turn_id: id,
            request_id: Some(uid()),
            origin: sakti_protocol::MissionTurnOrigin::Message,
            user_text: "propose".into(),
            assistant_text: String::new(),
            activity: None,
            status: sakti_protocol::MissionTurnStatus::Running,
            error_code: None,
            selection: mission.leader_selection,
        }
    }

    async fn close_turn(&self, turn: &str) {
        sqlx::query("UPDATE specify_turns SET state='completed' WHERE turn_id=?")
            .bind(turn)
            .execute(&self.db().await)
            .await
            .unwrap();
    }

    async fn turn_reply(&self, turn: &str) -> String {
        sqlx::query_scalar("SELECT reply FROM specify_turns WHERE turn_id=?")
            .bind(turn)
            .fetch_one(&self.db().await)
            .await
            .unwrap()
    }

    async fn propose(
        &self,
        turn: &sakti_protocol::MissionTurn,
        expected: u32,
        body: &Value,
    ) -> Option<u32> {
        let proposal = specify::parse_proposal(body).unwrap();
        self.service
            .save_leader_proposal(
                self.mission.lock().unwrap().clone(),
                turn,
                expected,
                proposal,
            )
            .await
            .unwrap()
            .map(|revision| revision.revision)
    }

    async fn submit(
        &self,
        turn: &sakti_protocol::MissionTurn,
        expected: u32,
        modes: Value,
    ) -> Result<Option<Value>, String> {
        self.service
            .save_leader_submission(
                self.mission.lock().unwrap().clone(),
                turn,
                expected,
                submit_plan(expected, modes),
            )
            .await
            .map(|saved| saved.map(|submission| serde_json::to_value(submission).unwrap()))
    }
}

#[tokio::test]
async fn one_proposal_saves_markdown_and_two_documents_atomically() {
    let f = Fixture::start().await;
    let (api, commit) = f.repo(API, "Exact criteria.\n").await;
    let _desktop = f.repo(DESKTOP, "Not selected.\n").await;
    let turn = f.open_turn(0).await;
    let body = json!({
        "markdown":"Specification body.",
        "projects":[],
        "references":[
            file(API, DOC, json!({"kind":"git","commit":commit})),
            note("shared_1", "Inline shared context")
        ]
    });
    assert_eq!(f.propose(&turn, 0, &body).await, Some(1));
    assert_eq!(f.get("/specification").await["current"]["revision"], 1);
    assert_eq!(
        f.get("/specification").await["current"]["content"]["markdown"],
        "Specification body."
    );
    assert_eq!(
        f.get("/specification").await["approved_revision"],
        Value::Null
    );
    let preview = f.preview(1).await;
    let saved = preview["references"].as_array().unwrap();
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[0]["source"]["kind"], "project");
    assert_eq!(saved[0]["purpose"], "acceptance_criteria");
    assert_eq!(saved[0]["version"], json!({"kind":"git","commit":commit}));
    assert_eq!(
        saved[1]["source"],
        json!({"kind":"mission","name":"shared.md"})
    );
    assert_eq!(saved[1]["version"]["kind"], "snapshot");
    assert_ne!(saved[0]["version"], saved[1]["version"]);
    let reply = f.turn_reply(&turn.turn_id).await;
    assert!(
        reply.contains("Host: Specification revision 1 saved for human review")
            && reply.contains("2 attached document(s)"),
        "{reply}"
    );
    // The saved set is the authoritative snapshot, not the staged draft.
    assert_eq!(f.preview(1).await, preview);
    assert_eq!(
        fs::read_to_string(api.join(DOC)).unwrap(),
        "Exact criteria.\n"
    );
    f.close_turn(&turn.turn_id).await;
    let plan = f
        .submit(&turn, 1, modes())
        .await
        .unwrap()
        .expect("submission saved");
    // A rejected second attachment can never disturb the previous revision,
    // its documents, or the submission recorded against it.
    let next = f.open_turn(1).await;
    let bad = json!({
        "markdown":"Replacement body.",
        "references":[
            file(API, DOC, json!({"kind":"git","commit":commit})),
            note("shared_2", "invalid\u{0}context")
        ]
    });
    assert_eq!(f.propose(&next, 1, &bad).await, None);
    let error = f.turn_reply(&next.turn_id).await;
    assert!(
        error.contains("Host: Specification proposal not saved (invalid_request)"),
        "{error}"
    );
    assert_eq!(f.get("/specification").await["current"]["revision"], 1);
    assert_eq!(f.preview(1).await, preview);
    let mut expected = plan.clone();
    expected["max_blocker"] = json!("contract_freeze_single_project_required");
    assert_eq!(f.get("/orchestration/submission").await, expected);
}

#[tokio::test]
async fn content_only_reference_only_clear_stale_and_stopped_proposals() {
    let f = Fixture::start().await;
    let turn = f.open_turn(0).await;
    let body = json!({"markdown":"one","references":[note("a","A")]});
    assert_eq!(f.propose(&turn, 0, &body).await, Some(1));
    f.close_turn(&turn.turn_id).await;
    // Content-only keeps the saved document set.
    let turn = f.open_turn(1).await;
    assert_eq!(
        f.propose(&turn, 1, &json!({"markdown":"two"})).await,
        Some(2)
    );
    assert_eq!(f.preview(2).await, f.preview(1).await);
    f.close_turn(&turn.turn_id).await;
    // Reference-only keeps the saved body.
    let turn = f.open_turn(2).await;
    let references = json!({"references":[note("b","B"),note("c","C")]});
    assert_eq!(f.propose(&turn, 2, &references).await, Some(3));
    assert_eq!(
        f.get("/specification/revisions/3").await["content"]["markdown"],
        "two"
    );
    let ids = f.preview(3).await["references"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(ids, ["b", "c"]);
    f.close_turn(&turn.turn_id).await;
    // An explicit empty list clears the set; it is not inherited.
    let turn = f.open_turn(3).await;
    let clear = json!({"markdown":"three","references":[]});
    assert_eq!(f.propose(&turn, 3, &clear).await, Some(4));
    assert_eq!(f.preview(4).await, json!({"references":[]}));
    f.close_turn(&turn.turn_id).await;
    // A stale base is a compare-and-set failure, never a silent overwrite.
    let turn = f.open_turn(1).await;
    assert_eq!(
        f.propose(&turn, 1, &json!({"markdown":"stale"})).await,
        None
    );
    assert!(f.turn_reply(&turn.turn_id).await.contains("not saved"));
    assert_eq!(f.get("/specification").await["current"]["revision"], 4);
    assert_eq!(f.preview(4).await, json!({"references":[]}));
    f.close_turn(&turn.turn_id).await;
    // A stopped turn saves nothing and reports nothing into its transcript.
    let turn = f.open_turn(4).await;
    f.close_turn(&turn.turn_id).await;
    assert_eq!(
        f.propose(&turn, 4, &json!({"markdown":"after stop"})).await,
        None
    );
    assert_eq!(f.turn_reply(&turn.turn_id).await, "");
    assert_eq!(f.get("/specification").await["current"]["revision"], 4);
    // An update that changes nothing, or content without a body, is rejected
    // before any checkout or database work.
    assert_eq!(
        specify::parse_proposal(&json!({})).err().unwrap(),
        "invalid_request"
    );
    assert_eq!(
        specify::parse_proposal(&json!({"projects":[]}))
            .err()
            .unwrap(),
        "invalid_request"
    );
}

#[tokio::test]
async fn submission_holds_three_previews_and_supersedes_by_revision() {
    let f = Fixture::start().await;
    f.repo(API, "Criteria.\n").await;
    for (n, text) in [(0, "one"), (1, "two"), (2, "three")] {
        assert_eq!(f.save(&draft(n, text)).await.0, 201);
    }
    let turn = f.open_turn(3).await;
    let first = f
        .submit(&turn, 3, modes())
        .await
        .unwrap()
        .expect("submission saved");
    assert_eq!(first["revision"], 3);
    assert_eq!(
        first["modes"],
        serde_json::from_value::<Value>(modes()).unwrap()
    );
    let mut expected = first.clone();
    expected["max_blocker"] = json!("contract_freeze_single_project_required");
    assert_eq!(f.get("/orchestration/submission").await, expected);
    assert_eq!(
        f.get("/specification").await["orchestration_submission"],
        first
    );
    assert!(f.turn_reply(&turn.turn_id).await.contains("not approved"));
    f.close_turn(&turn.turn_id).await;
    // An identical resubmission replays the stored id.
    let turn = f.open_turn(3).await;
    let again = f.submit(&turn, 3, modes()).await.unwrap().expect("replay");
    assert_eq!(again["submission_id"], first["submission_id"]);
    f.close_turn(&turn.turn_id).await;
    // A changed plan set supersedes it and becomes the only reviewable one.
    let mut changed = modes();
    changed["dag"]["steps"] = json!([slice("s9", API, vec![]), verify_step("v", vec!["s9"])]);
    let turn = f.open_turn(3).await;
    let second = f
        .submit(&turn, 3, changed)
        .await
        .unwrap()
        .expect("superseding submission");
    assert_ne!(second["submission_id"], first["submission_id"]);
    let mut expected = second.clone();
    expected["max_blocker"] = json!("contract_freeze_single_project_required");
    assert_eq!(f.get("/orchestration/submission").await, expected);
    f.close_turn(&turn.turn_id).await;
    let count = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM orchestration_submissions")
            .fetch_one(&f.db().await)
            .await
            .unwrap()
    };
    assert_eq!(count().await, 2);
    // An agent the Host cannot run is rejected instead of previewed.
    let turn = f.open_turn(3).await;
    let mut unrunnable = modes();
    unrunnable["seq"]["builder"]["agent_id"] = json!("unavailable");
    assert_eq!(
        f.submit(&turn, 3, unrunnable).await,
        Err("agent_unavailable".into())
    );
    assert_eq!(count().await, 2);
    f.close_turn(&turn.turn_id).await;
    // An invalid graph returns an actionable reason and stores nothing.
    let turn = f.open_turn(3).await;
    let mut regressive = modes();
    regressive["dag"]["steps"] = json!([
        slice("s1", API, vec![]),
        slice("s2", API, vec![]),
        verify_step("v", vec!["s1"])
    ]);
    assert_eq!(f.submit(&turn, 3, regressive).await.unwrap(), None);
    assert!(
        f.turn_reply(&turn.turn_id)
            .await
            .contains("not saved (verify_must_follow_every_step)"),
        "{}",
        f.turn_reply(&turn.turn_id).await
    );
    assert_eq!(count().await, 2);
    // A turn staged for an outdated revision cannot publish a newer plan set.
    assert_eq!(f.submit(&turn, 2, modes()).await.unwrap(), None);
    let mut expected = second.clone();
    expected["max_blocker"] = json!("contract_freeze_single_project_required");
    assert_eq!(f.get("/orchestration/submission").await, expected);
    f.close_turn(&turn.turn_id).await;
    // A new revision invalidates the unapproved submission without deleting it.
    assert_eq!(f.save(&draft(3, "four")).await.0, 201);
    assert_eq!(f.get("/orchestration/submission").await, Value::Null);
    assert_eq!(count().await, 2);
}

#[tokio::test]
async fn orchestration_approval_is_compare_and_set_and_replays() {
    let f = Fixture::start().await;
    f.repo(API, "Criteria.\n").await;
    for (n, text) in [(0, "one"), (1, "two"), (2, "three")] {
        assert_eq!(f.save(&draft(n, text)).await.0, 201);
    }
    let mission = f.mission.lock().unwrap().mission_id.clone();
    let turn = f.open_turn(3).await;
    let superseded = f
        .submit(&turn, 3, modes())
        .await
        .unwrap()
        .expect("first submission");
    f.close_turn(&turn.turn_id).await;
    let turn = f.open_turn(3).await;
    let mut changed = modes();
    changed["seq"]["steps"] = json!([todo_step("t1"), verify_step("v", vec!["t1"])]);
    let current = f
        .submit(&turn, 3, changed)
        .await
        .unwrap()
        .expect("superseding submission");
    f.close_turn(&turn.turn_id).await;
    let approval = |submission: &Value, revision: u32, mode: &str| {
        serde_json::from_value::<sakti_protocol::ApproveOrchestration>(json!({
            "request_id":uid(),"revision":revision,
            "submission_id":submission["submission_id"],"mode":mode
        }))
        .unwrap()
    };
    let recorded = |result: Result<sakti_protocol::OrchestrationSubmission, String>| {
        result.map(|submission| serde_json::to_value(submission).unwrap())
    };
    // The Client may still display an old card. Only the newest plan set is
    // authorizable, and the error identifies the conflict.
    assert_eq!(
        f.service
            .approve_orchestration(mission.clone(), approval(&superseded, 3, "dag"))
            .await
            .err()
            .unwrap(),
        "orchestration_conflict"
    );
    let request = approval(&current, 3, "dag");
    assert_eq!(
        recorded(
            f.service
                .approve_orchestration(mission.clone(), request.clone())
                .await
        ),
        Ok(current.clone())
    );
    // Repeating the same request replays the stored authorization.
    assert_eq!(
        recorded(
            f.service
                .approve_orchestration(mission.clone(), request.clone())
                .await
        ),
        Ok(current.clone())
    );
    let mut altered = request.clone();
    altered.mode = sakti_protocol::OrchestrationMode::Max;
    assert_eq!(
        f.service
            .approve_orchestration(mission.clone(), altered)
            .await
            .err()
            .unwrap(),
        "request_id_conflict"
    );
    let (approved, mode) = f
        .service
        .approved_orchestration(mission.clone())
        .await
        .unwrap()
        .expect("authorized selection");
    assert_eq!(mode, sakti_protocol::OrchestrationMode::Dag);
    assert_eq!(
        serde_json::to_value(approved).unwrap(),
        current,
        "the authorization pins the exact submission"
    );
    // A later draft retires the pending preview but the endpoint still
    // exposes the recorded authorization and the mode the user selected.
    assert_eq!(f.save(&draft(3, "four")).await.0, 201);
    let mut accepted = current.clone();
    accepted["approved_mode"] = json!("dag");
    assert_eq!(f.get("/orchestration/submission").await, accepted);
    assert_eq!(
        f.service
            .approve_orchestration(mission.clone(), approval(&current, 3, "dag"))
            .await
            .err()
            .unwrap(),
        "specification_conflict"
    );
    assert_eq!(
        f.service
            .approve_orchestration(mission.clone(), approval(&current, 4, "dag"))
            .await
            .err()
            .unwrap(),
        "orchestration_conflict"
    );
    assert_eq!(
        recorded(
            f.service
                .approve_orchestration(mission.clone(), request.clone())
                .await
        ),
        Ok(current.clone())
    );
    // Once Build owns the gate, a new authorization is refused while the
    // already accepted request still replays.
    sqlx::query("UPDATE mission_delivery_gate SET build_id=? WHERE mission_id=?")
        .bind(uid())
        .bind(&mission)
        .execute(&f.db().await)
        .await
        .unwrap();
    assert_eq!(
        f.service
            .approve_orchestration(mission.clone(), approval(&current, 4, "dag"))
            .await
            .err()
            .unwrap(),
        "mission_not_in_specify"
    );
    assert_eq!(
        recorded(f.service.approve_orchestration(mission, request).await),
        Ok(current)
    );
}

#[tokio::test]
async fn deliverables_and_ordered_coverage_persist_with_the_saved_revision() {
    let f = Fixture::start().await;
    let (_api, commit) = f.repo(API, "Exact criteria.\n").await;
    let turn = f.open_turn(0).await;
    let mut deliverables = contract_deliverables();
    deliverables[0]["reference_ids"] = json!(["shared_1"]);
    let body = json!({
        "markdown":"Contract body.",
        "references":[
            file(API, DOC, json!({"kind":"git","commit":commit})),
            note("shared_1", "Shared context")
        ],
        "deliverables":deliverables
    });
    assert_eq!(f.propose(&turn, 0, &body).await, Some(1));
    assert_eq!(
        f.get("/specification").await["current"]["content"]["deliverables"],
        deliverables
    );
    f.close_turn(&turn.turn_id).await;
    // A revision with a contract cannot be planned without its step mapping.
    let turn = f.open_turn(1).await;
    assert_eq!(f.submit(&turn, 1, modes()).await.unwrap(), None);
    let reply = f.turn_reply(&turn.turn_id).await;
    assert!(reply.contains("coverage_required"), "{reply}");
    assert_eq!(f.get("/orchestration/submission").await, Value::Null);
    f.close_turn(&turn.turn_id).await;

    let turn = f.open_turn(1).await;
    let saved = f
        .submit(&turn, 1, contract_modes())
        .await
        .unwrap()
        .expect("submission saved");
    assert_eq!(saved["revision"], 1);
    assert_eq!(saved["modes"]["coverage"], contract_coverage());
    // The Max Parallel readiness check blocks only execution. The checked
    // three-mode mapping still persists with the immutable submission.
    let mut expected = saved.clone();
    expected["max_blocker"] = json!("contract_freeze_single_project_required");
    assert_eq!(f.get("/orchestration/submission").await, expected);
    assert_eq!(
        f.get("/specification").await["orchestration_submission"],
        saved
    );
    f.close_turn(&turn.turn_id).await;
    let turn = f.open_turn(1).await;
    assert_eq!(f.propose(&turn, 1, &json!({"references":[]})).await, None);
    assert!(
        f.turn_reply(&turn.turn_id)
            .await
            .contains("deliverable_unknown_reference")
    );
    assert_eq!(f.get("/specification").await["current"]["revision"], 1);
    assert_eq!(f.get("/orchestration/submission").await, expected);
    f.close_turn(&turn.turn_id).await;
}

#[tokio::test]
async fn missing_prerequisite_is_rejected_and_a_corrected_preview_succeeds() {
    let f = Fixture::start().await;
    f.repo(API, "Criteria.\n").await;
    let turn = f.open_turn(0).await;
    let body = json!({"markdown":"Contract body.","deliverables":contract_deliverables()});
    assert_eq!(f.propose(&turn, 0, &body).await, Some(1));
    f.close_turn(&turn.turn_id).await;
    let count = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM orchestration_submissions")
            .fetch_one(&f.db().await)
            .await
            .unwrap()
    };
    let turn = f.open_turn(1).await;
    let baseline = f
        .submit(&turn, 1, contract_modes())
        .await
        .unwrap()
        .expect("baseline preview");
    f.close_turn(&turn.turn_id).await;
    assert_eq!(count().await, 1);

    // captain-migration requires callable-builder, but this DAG maps it first.
    let mut broken = contract_modes();
    broken["coverage"]["dag"] = json!({
        "s1":["captain-migration"],
        "s2":["callable-builder","managed-build-migration"]
    });
    let turn = f.open_turn(1).await;
    assert_eq!(f.submit(&turn, 1, broken).await.unwrap(), None);
    let reply = f.turn_reply(&turn.turn_id).await;
    assert!(
        reply.contains("deliverable_prerequisite_unsatisfied"),
        "{reply}"
    );
    let mut untouched = baseline.clone();
    untouched["max_blocker"] = json!("contract_freeze_single_project_required");
    assert_eq!(f.get("/orchestration/submission").await, untouched);
    assert_eq!(count().await, 1);
    f.close_turn(&turn.turn_id).await;

    // The same saved revision accepts a corrected ordering as a new preview.
    let mut corrected = contract_modes();
    corrected["coverage"]["dag"] = json!({
        "s1":["callable-builder","captain-migration"],
        "s2":["managed-build-migration"]
    });
    let turn = f.open_turn(1).await;
    let saved = f
        .submit(&turn, 1, corrected.clone())
        .await
        .unwrap()
        .expect("corrected preview");
    assert_ne!(saved["submission_id"], baseline["submission_id"]);
    assert_eq!(saved["modes"]["coverage"], corrected["coverage"]);
    let mut expected = saved.clone();
    expected["max_blocker"] = json!("contract_freeze_single_project_required");
    assert_eq!(f.get("/orchestration/submission").await, expected);
    assert_eq!(count().await, 2);
    f.close_turn(&turn.turn_id).await;
}

#[tokio::test]
async fn legacy_revision_without_a_contract_keeps_its_reviewable_path() {
    let f = Fixture::start().await;
    f.repo(API, "Criteria.\n").await;
    for (n, text) in [(0, "one"), (1, "two")] {
        assert_eq!(f.save(&draft(n, text)).await.0, 201);
    }
    // A pre-contract revision still decodes, previews, and reads exactly.
    let specification = f.get("/specification").await;
    assert_eq!(specification["current"]["revision"], 2);
    assert_eq!(
        specification["current"]["content"]["deliverables"],
        Value::Null,
        "legacy revisions keep the optional field absent"
    );
    assert_eq!(
        f.get("/specification/revisions/2").await["content"]["markdown"],
        "two"
    );
    assert_eq!(
        f.get("/specification/revisions/1").await["content"]["markdown"],
        "one"
    );
    let saved = f.get("/specification").await;
    assert_eq!(
        saved["current"]["content"]["markdown"],
        specification["current"]["content"]["markdown"]
    );
}
