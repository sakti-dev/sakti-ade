//! Standalone service contract, before the integrator adds this module to main.
#[allow(
    dead_code,
    reason = "Standalone service uses one Host connection policy"
)]
#[path = "../src/db/shared.rs"]
mod db;
#[allow(
    dead_code,
    reason = "Standalone router uses the shared permission mode"
)]
#[path = "../src/missions/contract/mod.rs"]
mod lifecycle_contract;
#[path = "../src/missions/approval/mod.rs"]
mod missions;
use missions::{Missions, Ports};
use reylo::sqlx::{
    self, SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use sakti_protocol::{
    ApproveMissionProposal, CreateMissionProposal, Exploration, LeaderAttemptStatus, PlanSnapshot,
    PlanTurn, PlanTurnErrorCode, PlanTurnStatus, ProposalInput,
};
use serde_json::{Value, json};
use std::{
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::watch,
    task::JoinHandle,
};
use uuid::Uuid;
const CREATE: &str = include_str!("../../../tests/fixtures/protocol/mission/create-proposal.json");
const APPROVE: &str = include_str!("../../../tests/fixtures/protocol/mission/approve.json");
const EVIDENCE: &str = include_str!("../../../tests/fixtures/protocol/exploration/completed.json");
const PROPOSALS: &str = "/v1/mission-proposals";
const MISSIONS: &str = "/v1/missions";

fn uid() -> String {
    Uuid::new_v4().to_string()
}

fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "fixture@localhost")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "fixture@localhost")
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "fixture Git failed: {args:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

struct Fixture {
    root: PathBuf,
    ports: Ports,
    turns: Arc<Mutex<Vec<PlanTurn>>>,
    preparation: Arc<Mutex<Option<ProposalInput>>>,
    prepare_calls: Arc<AtomicUsize>,
    runs: Arc<AtomicUsize>,
    available: Arc<AtomicBool>,
    evidence: Arc<Mutex<Exploration>>,
}

impl Fixture {
    async fn new() -> Self {
        let root = std::env::temp_dir().join(format!("sakti-missions-{}", uid()));
        fs::create_dir(&root).unwrap();
        let req: CreateMissionProposal = serde_json::from_str(CREATE).unwrap();
        let approve: ApproveMissionProposal = serde_json::from_str(APPROVE).unwrap();
        let evidence: Exploration = serde_json::from_str(EVIDENCE).unwrap();
        let connection = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(root.join("host.sqlite3"))
                    .create_if_missing(true),
            )
            .await
            .unwrap();
        // Mount the router's current tables without changing the fixture's schema version.
        sqlx::raw_sql("CREATE TABLE projects(project_id TEXT PRIMARY KEY,name TEXT NOT NULL,root_path TEXT NOT NULL,common_dir TEXT UNIQUE NOT NULL);
            CREATE TABLE plan_turns(sequence INTEGER PRIMARY KEY,request_id TEXT UNIQUE NOT NULL,status TEXT NOT NULL,user_text TEXT NOT NULL,assistant_text TEXT NOT NULL,error_code TEXT,error_project_id TEXT);
            CREATE TABLE plan_turn_projects(request_id TEXT, project_id TEXT, name TEXT, commit_id TEXT,PRIMARY KEY(request_id,project_id));
            CREATE TABLE explorations(exploration_id TEXT PRIMARY KEY,request_id TEXT NOT NULL UNIQUE); PRAGMA user_version=2;")
        .execute(&connection)
        .await
        .unwrap();
        sqlx::raw_sql(include_str!("fixtures/schema/missions.sql"))
            .execute(&connection)
            .await
            .unwrap();
        sqlx::raw_sql(include_str!("fixtures/schema/delivery-gate.sql"))
            .execute(&connection)
            .await
            .unwrap();
        sqlx::raw_sql(include_str!("fixtures/schema/specify.sql"))
            .execute(&connection)
            .await
            .unwrap();
        sqlx::raw_sql(concat!(
            include_str!("fixtures/schema/build.sql"),
            include_str!("fixtures/schema/lifecycle.sql"),
            include_str!("fixtures/schema/workers.sql"),
            include_str!("fixtures/schema/mission-permissions.sql"),
        ))
        .execute(&connection)
        .await
        .unwrap();
        let version: i64 = sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&connection)
            .await
            .unwrap();
        assert_eq!(version, 2);
        let mut locations = std::collections::BTreeMap::new();
        for entry in &evidence.project_scope {
            let path = root.join(&entry.name);
            fs::create_dir(&path).unwrap();
            git(&path, &["init", "-q", "-b", "main"]);
            git(&path, &["commit", "--allow-empty", "-qm", "fixture"]);
            sqlx::query("INSERT INTO projects VALUES(?1,?2,?3,?4)")
                .bind(&entry.project_id)
                .bind(&entry.name)
                .bind(path.to_str())
                .bind(path.join(".git").to_str())
                .execute(&connection)
                .await
                .unwrap();
            locations.insert(entry.project_id.clone(), path);
        }
        connection.close().await;
        let turn = PlanTurn {
            runtime_operation_id: None,
            request_id: req.origin_request_id,
            status: PlanTurnStatus::Completed,
            user_text: "review this".into(),
            assistant_text: "text is never authority to approve".into(),
            error_code: None,
            project_scope: vec![],
            error_project_id: None,
            exploration_id: None,
            agent_selection: None,
            activity: None,
        };
        let turns = Arc::new(Mutex::new(vec![turn]));
        let preparation = Arc::new(Mutex::new(Some(req.input)));
        let evidence = Arc::new(Mutex::new(evidence));
        let runs = Arc::new(AtomicUsize::new(0));
        let prepare_calls = Arc::new(AtomicUsize::new(0));
        let available = Arc::new(AtomicBool::new(false));
        let ports = Ports {
            plan_snapshot: {
                let turns = turns.clone();
                Arc::new(move || {
                    let turns = turns.lock().unwrap().clone();
                    Box::pin(async move {
                        Ok(PlanSnapshot {
                            turns,
                            models: None,
                        })
                    })
                })
            },
            exploration: {
                let evidence = evidence.clone();
                Arc::new(move |id| {
                    let e = evidence.lock().unwrap().clone();
                    Box::pin(async move { Ok((e.exploration_id == id).then_some(e)) })
                })
            },
            project_location: Arc::new(move |id| {
                let p = locations.get(&id).cloned();
                Box::pin(async move { p.ok_or_else(|| "unknown_project".to_owned()) })
            }),
            validate_agent: Arc::new(move |s| {
                Box::pin(async move {
                    if s.profile_id.is_some() {
                        Err("profile_mismatch".into())
                    } else if s.configuration.agent_id != "mistral-vibe" {
                        Err("unknown_agent".into())
                    } else if s.configuration.model.is_some() || !s.configuration.options.is_empty()
                    {
                        Err("unsupported_configuration".into())
                    } else {
                        Ok(s)
                    }
                })
            }),
            default_agent: Arc::new(move || {
                let value = approve.leader_selection.clone();
                Box::pin(async move { Ok(Some(value)) })
            }),
            prepare_proposal: {
                let calls = prepare_calls.clone();
                let preparation = preparation.clone();
                Arc::new(move |turn| {
                    assert_eq!(turn.status, PlanTurnStatus::Completed);
                    calls.fetch_add(1, Ordering::SeqCst);
                    let input = preparation.lock().unwrap().clone();
                    Box::pin(async move { Ok(input) })
                })
            },
            run_leader: {
                let calls = runs.clone();
                let available = available.clone();
                Arc::new(move |m, _stop| {
                    assert_eq!(m.leader_attempt.status, LeaderAttemptStatus::Running);
                    calls.fetch_add(1, Ordering::SeqCst);
                    let available = available.load(Ordering::SeqCst);
                    Box::pin(async move {
                        let mut a = m.leader_attempt;
                        if available {
                            a.status = LeaderAttemptStatus::Completed;
                            a.assistant_text = "Fixture reply".into();
                        } else {
                            a.status = LeaderAttemptStatus::Failed;
                            a.error_code = Some(PlanTurnErrorCode::HarnessUnavailable);
                        }
                        Ok(a)
                    })
                })
            },
        };
        Self {
            root,
            ports,
            turns,
            preparation,
            prepare_calls,
            runs,
            available,
            evidence,
        }
    }

    async fn service(&self) -> Missions {
        missions::open(&self.root, self.ports.clone())
            .await
            .unwrap()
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

    async fn count(&self, sql: &'static str) -> u32 {
        let db = self.db().await;
        let value = sqlx::query_scalar(sql).fetch_one(&db).await.unwrap();
        db.close().await;
        value
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

struct Http {
    addr: SocketAddr,
    task: JoinHandle<()>,
}

impl Drop for Http {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Http {
    async fn new(service: Missions) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            axum::serve(listener, missions::router(service))
                .await
                .unwrap();
        });
        Self { addr, task }
    }

    async fn call(&self, method: &str, path: &str, body: &Value) -> (u16, Value) {
        let mut stream = TcpStream::connect(self.addr).await.unwrap();
        let data = if body.is_null() {
            String::new()
        } else {
            body.to_string()
        };
        let message = format!(
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{data}",
            data.len()
        );
        stream.write_all(message.as_bytes()).await.unwrap();
        let mut raw = String::new();
        stream.read_to_string(&mut raw).await.unwrap();
        let (headers, data) = raw.split_once("\r\n\r\n").unwrap();
        assert!(
            headers
                .to_ascii_lowercase()
                .contains("cache-control: no-store"),
            "{headers}"
        );
        assert!(
            headers
                .to_ascii_lowercase()
                .contains("content-type: application/json"),
            "{headers}"
        );
        (
            headers.split_whitespace().nth(1).unwrap().parse().unwrap(),
            serde_json::from_str(data).unwrap(),
        )
    }

    async fn expect(&self, method: &str, path: &str, body: &Value, status: u16) -> Value {
        let (actual, body) = self.call(method, path, body).await;
        assert_eq!(actual, status, "{method} {path}: {body}");
        body
    }

    async fn draft(&self) -> String {
        let create = serde_json::from_str(CREATE).unwrap();
        self.expect("POST", PROPOSALS, &create, 201).await["proposal_id"]
            .as_str()
            .unwrap()
            .to_owned()
    }
}

fn approve_body() -> Value {
    serde_json::from_str(APPROVE).unwrap()
}

#[tokio::test]
async fn approval_is_one_transaction_and_replays_before_revalidation() {
    let f = Fixture::new().await;
    let service = f.service().await;
    assert!(service.suggested_leader().await.unwrap().is_some());
    let http = Http::new(service).await;
    let id = http.draft().await;
    let path = format!("{PROPOSALS}/{id}/approval");
    let approve = approve_body();
    let (a, b) = tokio::join!(
        http.call("POST", &path, &approve),
        http.call("POST", &path, &approve)
    );
    assert!(matches!((a.0, b.0), (200, 201) | (201, 200)));
    assert_eq!(a.1, b.1);
    let mission = &a.1["mission"];
    assert_eq!(mission["phase"], "specify");
    assert_eq!(mission["projects"].as_array().unwrap().len(), 2);
    assert_eq!(f.count("SELECT COUNT(*) FROM mission_approvals").await, 1);
    assert_eq!(f.count("SELECT COUNT(*) FROM mission_members").await, 2);
    assert_eq!(f.count("SELECT COUNT(*) FROM mission_attempts").await, 1);
    git(
        &f.root.join("API"),
        &["commit", "--allow-empty", "-qm", "new tip"],
    );
    f.turns.lock().unwrap().clear();
    // A lost response still replays when its dependencies are unavailable.
    drop(http);
    let reopened = f.service().await;
    let stored = reopened
        .lookup(mission["mission_id"].as_str().unwrap().to_owned())
        .await
        .unwrap();
    assert_eq!(serde_json::to_value(stored).unwrap(), *mission);
    let restarted = Http::new(reopened).await;
    assert_eq!(restarted.expect("POST", &path, &approve, 200).await, a.1);
    let mut wrong = approve.clone();
    wrong["leader_selection"]["configuration"]["model"] = json!("different");
    assert_eq!(
        restarted.expect("POST", &path, &wrong, 409).await["code"],
        "request_id_conflict"
    );
    let create = serde_json::from_str(CREATE).unwrap();
    assert_eq!(
        restarted.expect("POST", PROPOSALS, &create, 200).await["mission_id"],
        mission["mission_id"]
    );
    assert_eq!(f.runs.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn moved_and_deleted_branches_require_an_explicit_revision() {
    let f = Fixture::new().await;
    let h = Http::new(f.service().await).await;
    let id = h.draft().await;
    let proposal = format!("{PROPOSALS}/{id}");
    let approval = format!("{proposal}/approval");
    let api = f.root.join("API");
    let desktop = f.root.join("Desktop");
    let prior = git(&api, &["rev-parse", "HEAD"]);
    git(&api, &["commit", "--allow-empty", "-qm", "updated"]);
    let now = git(&api, &["rev-parse", "HEAD"]);
    // Move the fixture's HEAD without checking out or writing its tree; remove the reviewed name.
    git(&desktop, &["branch", "-m", "other"]);
    let conflict = h.expect("POST", &approval, &approve_body(), 409).await;
    assert_eq!(conflict["code"], "base_changed");
    let changes = conflict["changed_projects"].as_array().unwrap();
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0]["expected_commit"], prior);
    assert_eq!(changes[0]["current_commit"], now);
    assert!(changes[1]["current_commit"].is_null());
    assert_eq!(f.count("SELECT COUNT(*) FROM mission_attempts").await, 0);
    git(&desktop, &["branch", "main", "other"]);
    let mut revision: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/protocol/mission/revise-proposal.json"
    ))
    .unwrap();
    // The shared revise fixture deliberately reuses the create operation UUID.
    assert_eq!(
        h.expect("PUT", &proposal, &revision, 409).await["code"],
        "request_id_conflict"
    );
    revision["request_id"] = json!(uid());
    let revised = h.expect("PUT", &proposal, &revision, 200).await;
    assert_eq!(revised["revision"], 2);
    assert_eq!(revised["projects"][0]["base_commit"], now);
    assert_eq!(h.expect("PUT", &proposal, &revision, 200).await, revised);
    assert_eq!(
        h.expect("POST", &approval, &approve_body(), 409).await["code"],
        "stale_revision"
    );
    let mut approved = approve_body();
    approved["revision"] = json!(2);
    h.expect("POST", &approval, &approved, 201).await;
    revision["request_id"] = json!(uid());
    revision["expected_revision"] = json!(2);
    assert_eq!(
        h.expect("PUT", &proposal, &revision, 409).await["code"],
        "proposal_approved"
    );
    assert_eq!(f.count("SELECT COUNT(*) FROM mission_revisions").await, 2);
    assert_eq!(git(&api, &["rev-parse", "HEAD"]), now);
}

async fn wait_state(http: &Http, path: &str, expected: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let m = http.expect("GET", path, &Value::Null, 200).await;
            if m["leader_attempt"]["status"] == expected {
                return m;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("durable attempt did not reach expected state")
}

#[tokio::test]
async fn running_is_interrupted_queued_is_dispatched_and_concurrent_retry_is_single() {
    let mut f = Fixture::new().await;
    let entered = Arc::new(tokio::sync::Notify::new());
    let real_port = f.ports.run_leader.clone();
    f.ports.run_leader = {
        let entered = entered.clone();
        Arc::new(move |m, _stop| {
            let entered = entered.clone();
            Box::pin(async move {
                assert_eq!(m.leader_attempt.status, LeaderAttemptStatus::Running);
                entered.notify_one();
                std::future::pending().await
            })
        })
    };
    let service = f.service().await;
    let h = Http::new(service.clone()).await;
    let proposal = h.draft().await;
    let first = h
        .expect(
            "POST",
            &format!("{PROPOSALS}/{proposal}/approval"),
            &approve_body(),
            201,
        )
        .await;
    let id = first["mission"]["mission_id"].as_str().unwrap();
    let path = format!("{MISSIONS}/{id}");
    let (shutdown, stop) = watch::channel(false);
    let handle = tokio::spawn(async move { service.run_pending(stop).await });
    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .unwrap();
    assert_eq!(
        h.expect("GET", &path, &Value::Null, 200).await["leader_attempt"]["status"],
        "running"
    );
    let origin = uid();
    let mut turn = f.turns.lock().unwrap()[0].clone();
    turn.request_id = origin.clone();
    f.turns.lock().unwrap().push(turn);
    let mut create: Value = serde_json::from_str(CREATE).unwrap();
    create["request_id"] = json!(uid());
    create["origin_request_id"] = json!(origin);
    let second = h.expect("POST", PROPOSALS, &create, 201).await;
    let pid = second["proposal_id"].as_str().unwrap();
    let queued = h
        .expect(
            "POST",
            &format!("{PROPOSALS}/{pid}/approval"),
            &approve_body(),
            201,
        )
        .await;
    let other = format!(
        "{MISSIONS}/{}",
        queued["mission"]["mission_id"].as_str().unwrap()
    );
    handle.abort();
    assert!(handle.await.unwrap_err().is_cancelled());
    drop(shutdown);
    drop(h);
    f.ports.run_leader = real_port;
    let service = f.service().await;
    let h = Http::new(service.clone()).await;
    let interrupted = h.expect("GET", &path, &Value::Null, 200).await;
    assert_eq!(interrupted["leader_attempt"]["status"], "interrupted");
    assert_eq!(
        interrupted["leader_attempt"]["error_code"],
        "host_interrupted"
    );
    assert_eq!(
        h.expect("GET", &other, &Value::Null, 200).await["leader_attempt"]["status"],
        "queued"
    );
    let (shutdown, stop) = watch::channel(false);
    let worker = tokio::spawn(async move { service.run_pending(stop).await });
    let failed = wait_state(&h, &other, "failed").await;
    assert_eq!(
        failed["leader_attempt"]["error_code"],
        "harness_unavailable"
    );
    assert_eq!(f.runs.load(Ordering::SeqCst), 1);
    f.available.store(true, Ordering::SeqCst);
    let body = json!({"request_id": uid(),
            "expected_attempt_id": interrupted["leader_attempt"]["attempt_id"]});
    let retry = format!("{path}/leader-retries");
    let (a, b) = tokio::join!(h.call("POST", &retry, &body), h.call("POST", &retry, &body));
    assert!(matches!((a.0, b.0), (200, 202) | (202, 200)));
    assert_eq!(
        a.1["leader_attempt"]["attempt_id"],
        b.1["leader_attempt"]["attempt_id"]
    );
    let done = wait_state(&h, &path, "completed").await;
    assert_eq!(done["leader_attempt"]["assistant_text"], "Fixture reply");
    assert_eq!(done["conversation_id"], interrupted["conversation_id"]);
    assert_eq!(h.expect("POST", &retry, &body, 200).await, done);
    let mut stale = body.clone();
    stale["request_id"] = json!(uid());
    assert_eq!(
        h.expect("POST", &retry, &stale, 409).await["code"],
        "leader_attempt_conflict"
    );
    let mut changed = body.clone();
    changed["expected_attempt_id"] = done["leader_attempt"]["attempt_id"].clone();
    assert_eq!(
        h.expect("POST", &retry, &changed, 409).await["code"],
        "request_id_conflict"
    );
    assert_eq!(f.count("SELECT COUNT(*) FROM mission_attempts").await, 3);
    assert_eq!(f.runs.load(Ordering::SeqCst), 2);
    shutdown.send(true).unwrap();
    worker.await.unwrap().unwrap();
}

#[tokio::test]
async fn preparation_is_structured_optional_and_origin_deduplicated() {
    let f = Fixture::new().await;
    let s = f.service().await;
    let mut turn = f.turns.lock().unwrap()[0].clone();
    turn.status = PlanTurnStatus::Running;
    assert!(s.prepare_from_turn(turn.clone()).await.unwrap().is_none());
    assert_eq!(f.prepare_calls.load(Ordering::SeqCst), 0);
    turn.status = PlanTurnStatus::Completed;
    let mut input = f.preparation.lock().unwrap().take().unwrap();
    assert!(s.prepare_from_turn(turn.clone()).await.unwrap().is_none());
    input.brief.exploration_ids = vec![f.evidence.lock().unwrap().exploration_id.clone()];
    f.evidence.lock().unwrap().status = PlanTurnStatus::Failed;
    *f.preparation.lock().unwrap() = Some(input);
    assert_eq!(
        s.prepare_from_turn(turn.clone()).await.unwrap_err(),
        "exploration_unavailable"
    );
    f.evidence.lock().unwrap().status = PlanTurnStatus::Completed;
    let (a, b) = tokio::join!(
        s.prepare_from_turn(turn.clone()),
        s.prepare_from_turn(turn.clone())
    );
    let draft = a.unwrap().unwrap();
    assert_eq!(draft, b.unwrap().unwrap());
    let calls = f.prepare_calls.load(Ordering::SeqCst);
    assert_eq!(s.prepare_from_turn(turn).await.unwrap(), Some(draft));
    assert_eq!(f.prepare_calls.load(Ordering::SeqCst), calls);
    assert_eq!(f.count("SELECT COUNT(*) FROM mission_proposals").await, 1);
    assert_eq!(f.count("SELECT COUNT(*) FROM mission_approvals").await, 0);
    let db = f.db().await;
    let snapshot: String = sqlx::query_scalar("SELECT evidence_json FROM mission_revisions")
        .fetch_one(&db)
        .await
        .unwrap();
    db.close().await;
    assert_eq!(
        serde_json::from_str::<Vec<Exploration>>(&snapshot).unwrap(),
        vec![f.evidence.lock().unwrap().clone()]
    );
}

#[tokio::test]
async fn validation_and_pagination_report_frozen_errors_without_writes() {
    let f = Fixture::new().await;
    let h = Http::new(f.service().await).await;
    let valid: Value = serde_json::from_str(CREATE).unwrap();
    let mut bad = valid.clone();
    bad["input"]["brief"]["title"] = json!("x".repeat(129));
    assert_eq!(
        h.expect("POST", PROPOSALS, &bad, 413).await["code"],
        "request_too_large"
    );
    bad["input"]["brief"]["objective"] = json!("x".repeat(65536));
    h.expect("POST", PROPOSALS, &bad, 413).await;
    let mut forged = valid.clone();
    forged["input"]["projects"][0]["base_commit"] = json!("a".repeat(40));
    h.expect("POST", PROPOSALS, &forged, 400).await;
    let mut dup = valid.clone();
    dup["input"]["projects"][1] = dup["input"]["projects"][0].clone();
    h.expect("POST", PROPOSALS, &dup, 400).await;
    let mut branch = valid.clone();
    branch["input"]["projects"][0]["base_branch"] = json!("refs/heads/main^{tree}");
    h.expect("POST", PROPOSALS, &branch, 400).await;
    let mut origin = valid.clone();
    origin["origin_request_id"] = json!(uid());
    assert_eq!(
        h.expect("POST", PROPOSALS, &origin, 404).await["code"],
        "origin_turn_not_found"
    );
    f.turns.lock().unwrap()[0].status = PlanTurnStatus::Failed;
    assert_eq!(
        h.expect("POST", PROPOSALS, &valid, 422).await["code"],
        "origin_turn_not_completed"
    );
    f.turns.lock().unwrap()[0].status = PlanTurnStatus::Completed;
    let mut unknown = valid.clone();
    unknown["input"]["projects"][0]["project_id"] = json!(uid());
    assert_eq!(
        h.expect("POST", PROPOSALS, &unknown, 422).await["code"],
        "unknown_project"
    );
    assert_eq!(f.count("SELECT COUNT(*) FROM mission_proposals").await, 0);
    h.draft().await;
    let mut second = valid.clone();
    let new_origin = uid();
    let mut turn = f.turns.lock().unwrap()[0].clone();
    turn.request_id = new_origin.clone();
    f.turns.lock().unwrap().push(turn);
    second["request_id"] = json!(uid());
    second["origin_request_id"] = json!(new_origin);
    h.expect("POST", PROPOSALS, &second, 201).await;
    let first = h
        .expect("GET", &format!("{PROPOSALS}?limit=1"), &Value::Null, 200)
        .await;
    let cursor = first["next_cursor"].as_str().unwrap();
    let next = h
        .expect(
            "GET",
            &format!("{PROPOSALS}?limit=1&after={cursor}"),
            &Value::Null,
            200,
        )
        .await;
    assert!(next["next_cursor"].is_null());
    assert_ne!(first["proposals"][0], next["proposals"][0]);
    for path in [
        format!("{PROPOSALS}?limit=0"),
        format!("{PROPOSALS}?after=0"),
        format!("{PROPOSALS}?after={cursor}&origin_request_id={new_origin}"),
        format!("{MISSIONS}?after={cursor}"),
    ] {
        assert_eq!(
            h.expect("GET", &path, &Value::Null, 400).await["code"],
            "invalid_request"
        );
    }
    let matches = h
        .expect(
            "GET",
            &format!("{PROPOSALS}?origin_request_id={new_origin}"),
            &Value::Null,
            200,
        )
        .await;
    assert_eq!(matches["proposals"].as_array().unwrap().len(), 1);
    assert_eq!(matches["proposals"][0]["origin_request_id"], new_origin);
    assert_eq!(
        h.expect("GET", &format!("{MISSIONS}/{}", uid()), &Value::Null, 404)
            .await["code"],
        "mission_not_found"
    );
}
