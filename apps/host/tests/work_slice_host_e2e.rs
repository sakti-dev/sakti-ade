//! Public Host boundary with a controlled, credential-free peer and real local repositories.
#[allow(dead_code)]
mod support;

use reqwest::{Client, Method};
use reylo::sqlx::{
    self,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};
use support::{Case, MISSION, fixture, git, id, until};

const API: &str = "33333333-3333-4333-8333-333333333333";

fn provision_worker(c: &Case) -> std::path::PathBuf {
    let root = c.0.join("data/harnesses");
    let agent = root.join("mistral-vibe");
    let op = id();
    let bin = agent.join("versions").join(&op).join(".venv/bin");
    fs::create_dir_all(&bin).unwrap();
    let python = fs::read_link(c.0.join("python3")).unwrap();
    let peer = include_str!("worker_execution_fixtures/peer.py").replacen(
        "#!/usr/bin/env python3",
        &format!("#!{}", python.display()),
        1,
    );
    let path = bin.join("vibe-acp");
    fs::write(&path, &peer).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    let active = json!({"op":op,"relative":".venv/bin/vibe-acp","version":"3.2.1",
        "integrity":"fixture","sha256":format!("{:x}",Sha256::digest(peer)),"npm_tree":null});
    fs::write(agent.join("active.json"), active.to_string()).unwrap();
    fs::write(
        root.join("operations.json"),
        json!({
            "latest":{"mistral-vibe":op},
            "by_id":{(op.as_str()):{"agent_id":"mistral-vibe","requested_version":"3.2.1","request_id":op,
                "active_version":"3.2.1","state":"installed","error_code":null}}
        })
        .to_string(),
    )
    .unwrap();
    fs::write(bin.join("mode"), "full_access").unwrap();
    fs::write(bin.join("chat-fixture"), "").unwrap();
    bin
}

fn graph() -> Value {
    json!({"slices":[
        {"id":"z","project_id":API,"title":"Backend","objective":"Implement search","depends_on":[]},
        {"id":"a","project_id":API,"title":"Checks","objective":"Add tests","depends_on":[]},
        {"id":"join","project_id":API,"title":"Combine","objective":"Check together","depends_on":["a","z"]}
    ]})
}

async fn case(answer: &str) -> Case {
    case_with_base(answer, |_| {}).await
}

async fn case_with_base(answer: &str, setup: impl FnOnce(&Path)) -> Case {
    let c = Case::new();
    c.repositories();
    setup(&c.0.join("API"));
    c.seed_mission();
    // A non-default frozen model must be honored, including after restart.
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(c.database())
                .create_if_missing(true),
        )
        .await
        .unwrap();
    sqlx::query(
        "UPDATE mission_approvals SET selection_json=json_set(selection_json,'$.configuration.model','large')",
    )
    .execute(&db)
    .await
    .unwrap();
    db.close().await;
    fs::write(c.0.join("answer"), answer).unwrap();
    let python = fs::read_link(c.0.join("python3")).unwrap();
    let peer = c.0.join("leader");
    fs::write(
        &peer,
        format!(
            "#!{}\n{}",
            python.display(),
            include_str!("work_slice_fixtures/leader.py")
        ),
    )
    .unwrap();
    fs::set_permissions(peer, fs::Permissions::from_mode(0o700)).unwrap();
    c
}

struct Host {
    child: Child,
    http: Client,
    origin: String,
    log: std::path::PathBuf,
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Host {
    async fn start(c: &Case) -> Self {
        let log = c.0.join(id());
        let mut host = Self {
            child: Command::new(env!("CARGO_BIN_EXE_sakti-host"))
                .env_clear()
                .envs(std::env::var_os("SAKTI_CODEDB_BIN").map(|bin| ("SAKTI_CODEDB_BIN", bin)))
                .env("HOME", &c.0)
                .env("TOKIO_WORKER_THREADS", "2")
                .env("PATH", &c.0)
                .env("SAKTI_HOST_ADDR", "127.0.0.1:0")
                .env("SAKTI_HOST_DATA_DIR", c.0.join("data"))
                .env("RUST_LOG", "info,sakti_host::workers=debug")
                .env("SAKTI_VIBE_ACP_BIN", c.0.join("leader"))
                .current_dir(&c.0)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(fs::File::create(&log).unwrap())
                .spawn()
                .unwrap(),
            http: Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(10))
                .build()
                .unwrap(),
            origin: String::new(),
            log: log.clone(),
        };
        until(
            || {
                let log = fs::read_to_string(&log).unwrap();
                assert!(host.child.try_wait().unwrap().is_none(), "{log}");
                for line in log.lines() {
                    if let Ok(v) = serde_json::from_str::<Value>(line)
                        && v["fields"]["event"] == "host_started"
                    {
                        host.origin =
                            format!("http://{}", v["fields"]["address"].as_str().unwrap());
                        return true;
                    }
                }
                false
            },
            "Host startup",
        )
        .await;
        host
    }

    async fn exit(mut self, crash: bool) {
        if crash {
            self.child.kill().unwrap();
        } else {
            // SAFETY: this child belongs to the test and has not been reaped.
            assert_eq!(
                unsafe { libc::kill(self.child.id() as i32, libc::SIGTERM) },
                0
            );
        }
        tokio::time::timeout(
            Duration::from_secs(8),
            until(|| self.child.try_wait().unwrap().is_some(), "Host exit"),
        )
        .await
        .unwrap();
        assert_eq!(self.child.wait().unwrap().success(), !crash);
    }

    async fn request(&self, method: Method, path: &str, body: Value, status: u16) -> Value {
        let res = self
            .http
            .request(method, format!("{}{path}", self.origin))
            .header("Content-Type", "application/json")
            .body(if body.is_null() {
                String::new()
            } else {
                body.to_string()
            })
            .send()
            .await
            .unwrap();
        if path.ends_with("/work-slices") || path.ends_with("/workers") {
            assert_eq!(res.headers()["cache-control"], "no-store");
        }
        let code = res.status().as_u16();
        let body = res.text().await.unwrap();
        assert_eq!(code, status, "{path}: {body}");
        serde_json::from_str(&body).unwrap()
    }

    async fn get(&self, part: &str) -> Value {
        self.request(Method::GET, &format!("{MISSION}/{part}"), Value::Null, 200)
            .await
    }

    fn diagnostics(&self) -> String {
        ["leader-error", "worker-error", "script-error"]
            .into_iter()
            .map(|name| fs::read_to_string(self.log.with_file_name(name)).unwrap_or_default())
            .chain([fs::read_to_string(&self.log).unwrap_or_default()])
            .collect::<Vec<_>>()
            .join("\n")
    }

    async fn build(&self) -> Value {
        let mut req = fixture("specify/save-spec");
        req["request_id"] = json!(id());
        self.request(Method::PUT, &format!("{MISSION}/specification"), req, 201)
            .await;
        self.request(
            Method::POST,
            &format!("{MISSION}/specification/approval"),
            fixture("specify/approve-spec"),
            200,
        )
        .await;
        let mut op = fixture("build/approve");
        op["projects"] = self.get("build-preview").await["projects"].clone();
        self.request(Method::POST, &format!("{MISSION}/build"), op, 202)
            .await
    }

    async fn poll(&self, ready: impl Fn(&Value) -> bool) -> Value {
        self.poll_route("work-slices", ready).await
    }

    async fn poll_route(&self, route: &str, ready: impl Fn(&Value) -> bool) -> Value {
        let end = tokio::time::Instant::now() + Duration::from_secs(40);
        loop {
            let v = self.get(route).await;
            if ready(&v) {
                return v;
            }
            assert!(tokio::time::Instant::now() < end, "timeout: {v}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

fn mission_id() -> &'static str {
    MISSION.rsplit('/').next().unwrap()
}

async fn database(c: &Case) -> reylo::sqlx::SqlitePool {
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(c.database())
                .create_if_missing(true),
        )
        .await
        .unwrap()
}

/// A three-mode plan for the API Project used to exercise the approval gate.
fn orchestration_plan(submission: &str) -> Value {
    let agent = json!({"agent_id":"pi","model":"large","options":{}});
    json!({
        "submission_id": submission,
        "revision": 1,
        "source_turn_id": id(),
        "modes": {
            "seq": {"builder": agent, "steps": [
                {"kind":"todo","id":"read","title":"Read the contract"},
                {"kind":"verify","id":"v","title":"Verify","depends_on":["read"],"agent":agent}
            ]},
            "dag": {"steps": [
                {"kind":"work_slice","id":"api","title":"API","project_id":API,
                 "depends_on":[],"agent":agent},
                {"kind":"verify","id":"v","title":"Verify","depends_on":["api"],"agent":agent}
            ]},
            "max": {"steps": [
                {"kind":"contract_freeze","id":"freeze","title":"Freeze","project_id":API,
                 "depends_on":[],"agent":agent,"summary":"Publish the shared response schema"},
                {"kind":"work_slice","id":"api","title":"API","project_id":API,
                 "depends_on":["freeze"],"agent":agent},
                {"kind":"verify","id":"v","title":"Verify","depends_on":["freeze","api"],"agent":agent}
            ]}
        }
    })
}

async fn submit_orchestration(c: &Case, submission: &str) {
    insert_orchestration(c, submission, orchestration_plan(submission)).await;
}

async fn insert_orchestration(c: &Case, submission: &str, plan: Value) {
    let db = database(c).await;
    sqlx::query(
        "INSERT INTO orchestration_submissions(mission_id,submission_id,revision,payload)
         VALUES(?,?,?,?)",
    )
    .bind(mission_id())
    .bind(submission)
    .bind(plan["revision"].as_i64().unwrap())
    .bind(plan.to_string())
    .execute(&db)
    .await
    .unwrap();
    db.close().await;
}

async fn seed_references(c: &Case, snapshot: &str) {
    let db = database(c).await;
    let metadata = json!({
        "id":"spec","source":{"kind":"project","project_id":API,"path":"docs/spec.md"},
        "purpose":"acceptance_criteria","audience_project_ids":[],
        "version":{"kind":"snapshot","sha256":snapshot}
    });
    sqlx::query(
        "INSERT INTO specify_revision_references
         (mission_id,revision,ordinal,reference_id,metadata_json,content,sha256)
         VALUES(?,1,0,'spec',?,'# Contract\n',?)",
    )
    .bind(mission_id())
    .bind(metadata.to_string())
    .bind(snapshot)
    .execute(&db)
    .await
    .unwrap();
    // A Git-pinned historical source is evidence only. It must never become a
    // newly committed Build file, and its absence from the worktree is fine.
    let historical = format!("{:x}", Sha256::digest(b"# Historical contract\n"));
    let metadata = json!({
        "id":"history","source":{"kind":"project","project_id":API,"path":"docs/history.md"},
        "purpose":"context","audience_project_ids":[],
        "version":{"kind":"git","commit":"a".repeat(40)}
    });
    sqlx::query(
        "INSERT INTO specify_revision_references
         (mission_id,revision,ordinal,reference_id,metadata_json,content,sha256)
         VALUES(?,1,1,'history',?,'# Historical contract\n',?)",
    )
    .bind(mission_id())
    .bind(metadata.to_string())
    .bind(historical)
    .execute(&db)
    .await
    .unwrap();
    db.close().await;
}

async fn save_specification(host: &Host) {
    let mut save = fixture("specify/save-spec");
    save["request_id"] = json!(id());
    host.request(Method::PUT, &format!("{MISSION}/specification"), save, 201)
        .await;
}

fn approval(projects: Value, submission: Option<&str>, mode: Option<&str>) -> Value {
    let mut op = fixture("build/approve");
    op["request_id"] = json!(id());
    op["projects"] = projects;
    if let Some(submission) = submission {
        op["submission_id"] = json!(submission);
    }
    if let Some(mode) = mode {
        op["mode"] = json!(mode);
    }
    op
}
#[tokio::test]
async fn build_approval_consumes_the_reviewed_orchestration_selection() {
    let c = case("null").await;
    let host = Host::start(&c).await;
    save_specification(&host).await;
    let superseded = id();
    submit_orchestration(&c, &superseded).await;
    let submission = id();
    submit_orchestration(&c, &submission).await;
    assert_eq!(
        host.get("orchestration/submission").await["max_blocker"],
        "contract_freeze_single_project_required"
    );

    // A reviewed submission authorizes the current unapproved revision, so the
    // single Build path replaces the selection-only specification approval.
    let preview = host.get("build-preview").await;
    assert_eq!(preview["specification"]["revision"], 1);
    let projects = preview["projects"].clone();

    let route = format!("{MISSION}/build");
    let unknown = id();
    let rejected = [
        (
            approval(projects.clone(), None, None),
            409,
            "orchestration_selection_required",
        ),
        (
            approval(projects.clone(), Some(unknown.as_str()), Some("dag")),
            409,
            "orchestration_selection_stale",
        ),
        (
            approval(projects.clone(), Some(superseded.as_str()), Some("dag")),
            409,
            "orchestration_selection_stale",
        ),
        (
            approval(
                projects.clone(),
                Some(submission.as_str()),
                Some("parallel"),
            ),
            400,
            "invalid_request",
        ),
    ];
    for (body, code, expected) in rejected {
        assert_eq!(
            host.request(Method::POST, &route, body, code).await,
            json!({"code": expected})
        );
    }
    // A rejected attempt authorizes nothing.
    let db = database(&c).await;
    let builds: i64 = sqlx::query_scalar("SELECT count(*) FROM build_authorizations")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(builds, 0);
    db.close().await;

    let accepted = approval(projects.clone(), Some(&submission), Some("dag"));
    let build = host
        .request(Method::POST, &route, accepted.clone(), 202)
        .await;
    // Replaying the same request returns its authorization instead of starting again.
    assert_eq!(
        host.request(Method::POST, &route, accepted, 200).await["build_id"],
        build["build_id"]
    );
    let approved_plan = host.get("orchestration/submission").await;
    assert_eq!(approved_plan["submission_id"], submission);
    assert_eq!(approved_plan["approved_mode"], "dag");

    let db = database(&c).await;
    let approvals: Vec<(String, i64, String)> =
        sqlx::query_as("SELECT submission_id,revision,mode FROM orchestration_approvals")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(approvals, vec![(submission.clone(), 1, "dag".to_owned())]);
    let approved: Option<i64> = sqlx::query_scalar(
        "SELECT approved_revision FROM mission_delivery_gate WHERE mission_id=?",
    )
    .bind(mission_id())
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(approved, Some(1));
    let spec_approved: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM specify_approvals WHERE mission_id=? AND revision=1)",
    )
    .bind(mission_id())
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(
        spec_approved,
        "the single approval path approves the revision"
    );
    db.close().await;

    // A second Client window holding a different submission cannot start work.
    let other = id();
    submit_orchestration(&c, &other).await;
    assert_eq!(
        host.request(
            Method::POST,
            &route,
            approval(projects, Some(&other), Some("dag")),
            409
        )
        .await,
        json!({"code": "build_in_progress"})
    );
    let db = database(&c).await;
    let builds: i64 = sqlx::query_scalar("SELECT count(*) FROM build_authorizations")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(builds, 1);
    db.close().await;
    host.exit(false).await;
}

#[tokio::test]
async fn approval_rejects_a_document_that_changed_after_review() {
    let c = case("null").await;
    let repo = c.0.join("API");
    fs::create_dir_all(repo.join("docs")).unwrap();
    fs::write(repo.join("docs/spec.md"), "# Contract\n").unwrap();
    let digest = format!("{:x}", Sha256::digest(b"# Contract\n"));
    let host = Host::start(&c).await;
    save_specification(&host).await;
    let submission = id();
    submit_orchestration(&c, &submission).await;
    seed_references(&c, &digest).await;
    let preview = host.get("build-preview").await;
    let projects = preview["projects"].clone();

    // The reviewed snapshot is the only committable content, so an edit made
    // after review blocks approval instead of silently building it.
    fs::write(repo.join("docs/spec.md"), "# Contract changed\n").unwrap();
    let route = format!("{MISSION}/build-preview");
    assert_eq!(
        host.request(Method::GET, &route, Value::Null, 409).await,
        json!({"code": "worktree_conflict"})
    );
    let body = approval(projects, Some(&submission), Some("dag"));
    assert_eq!(
        host.request(Method::POST, &format!("{MISSION}/build"), body, 409)
            .await,
        json!({"code": "worktree_conflict"})
    );
    let db = database(&c).await;
    let builds: i64 = sqlx::query_scalar("SELECT count(*) FROM build_authorizations")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(builds, 0);
    db.close().await;
    host.exit(false).await;
}

#[tokio::test]
async fn leader_graph_requires_ready_build_and_rejects_invalid_submissions_atomically() {
    let mut bad_worker = graph();
    bad_worker["slices"][2]["worker"] = json!({"agent_id":"other","model":null,"options":{}});
    let mut foreign = graph();
    foreign["slices"][0]["project_id"] = json!(id());
    let mut duplicate = graph();
    duplicate["slices"][2]["depends_on"] = json!(["a", "a"]);
    let mut cycle = graph();
    cycle["slices"][0]["depends_on"] = json!(["join"]);
    let mut extra = graph();
    extra["slices"][0]["path"] = json!("/private/path");
    for answer in [
        "not JSON".to_owned(),
        bad_worker.to_string(),
        foreign.to_string(),
        duplicate.to_string(),
        cycle.to_string(),
        extra.to_string(),
    ] {
        let c = case(&answer).await;
        let host = Host::start(&c).await;
        c.hold("worktree");
        let build = host.build().await;
        c.reached("worktree").await;
        assert_eq!(
            host.get("work-slices").await,
            json!({
                "build_id":build["build_id"],"graph_state":"pending","error_code":null,"slices":[]
            })
        );
        assert!(c.prompts().is_empty());
        c.release("worktree");
        let state = host.poll(|s| s["graph_state"] == "failed").await;
        assert_eq!(
            state,
            json!({
                "build_id":build["build_id"],"graph_state":"failed","error_code":"planning_failed","slices":[]
            })
        );
        assert_eq!(c.prompts().len(), 1);
        assert_eq!(
            fs::read_to_string(c.0.join("created"))
                .unwrap()
                .lines()
                .count(),
            2
        );
        assert!(git(&c.0.join("API"), &["branch", "--list", "sakti/w/*"]).is_empty());
        host.exit(false).await;
    }
}

fn worker(c: &Case, slice: &Value) -> std::path::PathBuf {
    c.worktrees()
        .parent()
        .unwrap()
        .join("workers")
        .join(slice["attempt"]["attempt_id"].as_str().unwrap())
}

#[tokio::test]
async fn resume_all_releases_a_review_parked_before_its_first_queue() {
    let c = case(&json!({"slices":[
        {"id":"api","project_id":API,"title":"API","objective":"Inspect the result","depends_on":[]}
    ]}).to_string())
    .await;
    let host = Host::start(&c).await;
    host.build().await;
    let graph = host
        .poll(|snapshot| snapshot["slices"][0]["state"] == "prepared")
        .await;
    let key = graph["slices"][0]["attempt"]["attempt_id"]
        .as_str()
        .unwrap();
    host.exit(false).await;
    // Seed the committed boundary after the last integration but before its review is queued.
    {
        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(c.database())
                    .create_if_missing(true),
            )
            .await
            .unwrap();
        let mut tx = db.begin().await.unwrap();
        sqlx::query(
            "INSERT OR IGNORE INTO lifecycle_worker_attempts(
                 attempt_id,build_id,slice_id,project_id,base_commit,branch,path,directory_id,
                 state,version,permission_mode)
             SELECT attempt_id,build_id,slice_id,project_id,base_commit,branch,path,directory_id,
                 'completed',1,'full_access' FROM slice_attempts WHERE attempt_id=?",
        )
        .bind(key)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "UPDATE lifecycle_worker_attempts SET state='completed',error_code=NULL WHERE attempt_id=?",
        )
        .bind(key)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT OR IGNORE INTO lifecycle_current_workers
             SELECT build_id,slice_id,project_id,attempt_id FROM lifecycle_worker_attempts WHERE attempt_id=?",
        )
        .bind(key)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO lifecycle_completed_attempts
             SELECT attempt_id,base_commit FROM lifecycle_worker_attempts WHERE attempt_id=?",
        )
        .bind(key)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO lifecycle_integrations
             SELECT build_id,slice_id,project_id,attempt_id,base_commit,base_commit
             FROM lifecycle_worker_attempts WHERE attempt_id=?",
        )
        .bind(key)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        db.close().await;
    }
    fs::write(
        c.0.join("answer"),
        r#"{"verdict":"passed","summary":"The result is consistent."}"#,
    )
    .unwrap();
    let host = Host::start(&c).await;
    assert_eq!(host.get("lifecycle").await["resume_required"], true);
    assert_eq!(host.get("verify").await["state"], "waiting");
    assert_eq!(c.prompts().len(), 1);
    let request = json!({"request_id":id()});
    let route = format!("{MISSION}/resume-all");
    assert_eq!(
        host.request(Method::POST, &route, request.clone(), 202)
            .await,
        request
    );
    assert_eq!(
        host.request(Method::POST, &route, request.clone(), 200)
            .await,
        request
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let review = host.get("verify").await;
        if review["state"] == "passed" {
            assert_eq!(review["review"]["projects"].as_array().unwrap().len(), 2);
            break;
        }
        assert_ne!(
            review["state"],
            "failed",
            "{review}\n{}",
            host.diagnostics()
        );
        assert!(
            tokio::time::Instant::now() < deadline,
            "review: {review}; lifecycle: {}",
            host.get("lifecycle").await,
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let lifecycle = host.get("lifecycle").await;
    assert_eq!(lifecycle["phase"], "in_review");
    assert_eq!(lifecycle["resume_required"], false);
    assert_eq!(c.prompts().len(), 2);
    assert_eq!(host.get("merge").await["state"], "awaiting_approval");
    for project in ["API", "Desktop"] {
        let repo = c.0.join(project);
        fs::write(repo.join("source.txt"), project).unwrap();
        fs::remove_file(repo.join("notes.txt")).unwrap();
    }
    let merge = json!({"request_id":id(),"review_id":lifecycle["review_id"]});
    let route = format!("{MISSION}/merge");
    host.request(Method::POST, &route, merge, 202).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(45);
    loop {
        let result = host.get("merge").await;
        if result["state"] == "done" {
            assert!(
                result["projects"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|p| p["state"] == "merged")
            );
            break;
        }
        assert_ne!(result["state"], "needs_attention", "{result}");
        assert!(
            tokio::time::Instant::now() < deadline,
            "merge: {result}; lifecycle: {}",
            host.get("lifecycle").await,
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(host.get("lifecycle").await["phase"], "done");
    host.exit(false).await;
}

#[tokio::test]
async fn same_project_roots_are_isolated_and_prepared_is_not_success() {
    let mut answer = graph();
    answer["slices"][0]["worker"] = json!({"agent_id":"mistral-vibe","model":"small","options":{}});
    let c = case(&answer.to_string()).await;
    let repo = c.0.join("API");
    let pin = git(&repo, &["rev-parse", "HEAD"]);
    let index = fs::read(repo.join(".git/index")).unwrap();
    let host = Host::start(&c).await;
    let build = host.build().await;
    let s = host
        .poll(|s| {
            s["slices"][0]["worker_blocker"] == "runtime_unavailable"
                && s["slices"][1]["worker_blocker"] == "runtime_unavailable"
        })
        .await;
    let rows = &s["slices"];
    assert_eq!(rows[0]["worker"], answer["slices"][0]["worker"]);
    assert_eq!(
        rows[0]["worker_selection"],
        json!({"agent_id":"mistral-vibe","model":"small","source":"slice","frozen":true})
    );
    assert!(rows[1].get("worker").is_none());
    assert_eq!(
        rows[2]["worker_selection"],
        json!({"agent_id":"mistral-vibe","model":"large","source":"mission_default","frozen":false})
    );
    assert_eq!(rows[2].get("worker_blocker"), Some(&Value::Null));
    let workers = host.get("workers").await;
    assert_eq!(workers["workers"].as_array().unwrap().len(), 2);
    for row in &rows.as_array().unwrap()[..2] {
        let current = workers["workers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["attempt"]["attempt_id"] == row["attempt"]["attempt_id"])
            .unwrap();
        assert_eq!(current["selection"], row["worker_selection"]);
        assert_eq!(current["error_code"], row["worker_blocker"]);
        assert!(current.get("pending_permission").is_some());
    }
    assert_eq!(s["build_id"], build["build_id"]);
    assert_eq!(s["graph_state"], "ready");
    assert_eq!(s["error_code"], Value::Null);
    assert_eq!(s["slices"].as_array().unwrap().len(), 3);
    assert!(!s.to_string().contains(c.0.to_str().unwrap()));
    let slices = &s["slices"];
    assert_eq!(slices[0]["id"], "z");
    assert_eq!(slices[1]["id"], "a");
    assert_eq!(slices[2]["depends_on"], json!(["a", "z"]));
    assert_eq!(slices[2]["state"], "pending");
    assert!(slices[2]["attempt"].is_null());
    assert_ne!(
        slices[0]["attempt"]["attempt_id"],
        slices[1]["attempt"]["attempt_id"]
    );
    assert_ne!(
        slices[0]["attempt"]["branch"],
        slices[1]["attempt"]["branch"]
    );
    for slice in [&slices[0], &slices[1]] {
        let dir = worker(&c, slice);
        assert_eq!(slice["state"], "prepared");
        assert_eq!(slice["attempt"]["base_commit"], pin);
        assert_eq!(slice["attempt"].as_object().unwrap().len(), 4);
        assert!(slice["attempt"]["error_code"].is_null());
        assert_eq!(git(&dir, &["rev-parse", "HEAD"]), pin);
        assert_eq!(
            git(&dir, &["branch", "--show-current"]),
            slice["attempt"]["branch"].as_str().unwrap()
        );
        assert_eq!(fs::read_to_string(dir.join("source.txt")).unwrap(), "API");
    }
    assert_eq!(git(&repo, &["rev-parse", "refs/heads/main"]), pin);
    assert_eq!(git(&repo, &["branch", "--show-current"]), "main");
    assert_eq!(fs::read(repo.join(".git/index")).unwrap(), index);
    assert_eq!(
        fs::read_to_string(repo.join("source.txt")).unwrap(),
        "uncommitted"
    );
    assert_eq!(
        fs::read_to_string(repo.join("notes.txt")).unwrap(),
        "private notes"
    );
    // Failed Worker setup can independently queue an advisory Leader turn.
    // Count only graph dispatches when checking the durable graph identity.
    let graph_prompts = || {
        c.prompts()
            .into_iter()
            .filter(|entry| {
                entry["params"]["prompt"][2]["text"]
                    .as_str()
                    .is_some_and(|text| text.contains("Plan the approved Build"))
            })
            .collect::<Vec<_>>()
    };
    let prompts = graph_prompts();
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0]["model"], "large");
    let mission = fixture("mission/mission");
    let conversation = mission["conversation_id"].as_str().unwrap();
    assert_eq!(
        Path::new(prompts[0]["cwd"].as_str().unwrap()),
        c.0.join("data")
            .join(format!("specify-runtime-{conversation}"))
    );
    let context = prompts[0]["params"]["prompt"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|part| part["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        context.contains("Shared search") && context.contains(&pin) && context.contains(API),
        "{context}"
    );
    assert!(context.contains("orchestration.launch"));
    assert!(context.contains("sakti_codemode"));
    assert!(prompts[0]["params"]["_meta"]["saktiTools"].is_null());
    assert!(!context.contains(repo.to_str().unwrap()));
    host.exit(false).await;
    let host = Host::start(&c).await;
    assert_eq!(host.get("work-slices").await, s);
    assert_eq!(graph_prompts().len(), 1);
    host.exit(false).await;
}

async fn gated_case() -> Case {
    let mut answer = graph();
    answer["slices"].as_array_mut().unwrap().truncate(1);
    let c = case(&answer.to_string()).await;
    c.install_git_shim(include_str!("work_slice_fixtures/git.py"));
    c
}

#[tokio::test]
async fn kill_after_claim_and_after_git_recovers_same_attempt_without_repinning() {
    for point in ["claim", "created"] {
        let c = gated_case().await;
        c.hold(point);
        let host = Host::start(&c).await;
        host.build().await;
        c.reached(point).await;
        let snapshot = host.get("work-slices").await;
        let first = &snapshot["slices"][0];
        let dir = worker(&c, first);
        assert_eq!(first["state"], "preparing");
        assert_eq!(
            first["worker_selection"],
            json!({"agent_id":"mistral-vibe","model":"large","source":"mission_default","frozen":false})
        );
        assert_eq!(first.get("worker_blocker"), Some(&Value::Null));
        assert_eq!(dir.join(".git").exists(), point == "created");
        let mission = c.worktrees().join(API);
        let before = git(&mission, &["rev-parse", "HEAD"]);
        assert_eq!(first["attempt"]["base_commit"], before);
        git(
            &mission,
            &["commit", "-q", "--allow-empty", "-m", "Mission advances"],
        );
        let advanced = git(&mission, &["rev-parse", "HEAD"]);
        assert_ne!(before, advanced);
        host.exit(true).await;
        c.release(point);
        let host = Host::start(&c).await;
        let recovered = host.poll(|v| v["slices"][0]["state"] == "prepared").await;
        assert_eq!(recovered["slices"][0]["attempt"], first["attempt"]);
        assert_eq!(git(&dir, &["rev-parse", "HEAD"]), before);
        assert_eq!(git(&mission, &["rev-parse", "HEAD"]), advanced);
        assert_eq!(
            fs::read_to_string(c.0.join("created"))
                .unwrap()
                .lines()
                .count(),
            3
        );
        assert_eq!(c.prompts().len(), 1);
        host.exit(false).await;
    }
}

#[tokio::test]
async fn foreign_contents_in_reserved_directory_require_intervention() {
    let c = gated_case().await;
    c.hold("claim");
    let host = Host::start(&c).await;
    host.build().await;
    c.reached("claim").await;
    let original = host.get("work-slices").await;
    let dir = worker(&c, &original["slices"][0]);
    host.exit(true).await;
    c.release("claim");
    fs::write(dir.join("foreign"), "retain").unwrap();
    for _ in 0..2 {
        let host = Host::start(&c).await;
        let s = host
            .poll(|v| v["slices"][0]["state"] == "needs_attention")
            .await;
        let attempt = &s["slices"][0]["attempt"];
        assert_eq!(
            attempt["attempt_id"],
            original["slices"][0]["attempt"]["attempt_id"]
        );
        assert_eq!(attempt["error_code"], "needs_attention");
        assert_eq!(fs::read_to_string(dir.join("foreign")).unwrap(), "retain");
        assert!(!dir.join(".git").exists());
        assert_eq!(c.prompts().len(), 1);
        host.exit(false).await;
    }
}

#[tokio::test]
async fn dispatched_leader_is_terminal_on_crash_or_bounded_shutdown() {
    for crash in [true, false] {
        let c = case(&graph().to_string()).await;
        c.hold("leader");
        let host = Host::start(&c).await;
        host.build().await;
        c.reached("leader").await;
        assert_eq!(host.get("work-slices").await["graph_state"], "planning");
        host.exit(crash).await;
        c.release("leader");
        let host = Host::start(&c).await;
        let s = host.get("work-slices").await;
        assert_eq!(s["graph_state"], "interrupted");
        assert_eq!(s["error_code"], "host_interrupted");
        assert_eq!(s["slices"], json!([]));
        // Wait for the startup Build audit and two pump periods.
        tokio::time::sleep(Duration::from_millis(1200)).await;
        assert_eq!(host.get("work-slices").await, s);
        assert_eq!(c.prompts().len(), 1);
        host.exit(false).await;
    }
}

#[tokio::test]
async fn sanitized_errors_and_no_public_writer() {
    let c = case("null").await;
    let host = Host::start(&c).await;
    let path = format!("{MISSION}/work-slices");
    for (target, status, code) in [
        (
            "/v1/missions/bad/work-slices".into(),
            400,
            "invalid_request",
        ),
        (
            format!("/v1/missions/{}/work-slices", id()),
            404,
            "mission_not_found",
        ),
        (path.clone(), 404, "build_not_found"),
    ] {
        assert_eq!(
            host.request(Method::GET, &target, Value::Null, status)
                .await,
            json!({"code":code})
        );
    }
    assert_eq!(
        host.request(Method::POST, &path, graph(), 405).await,
        json!({"code":"invalid_request"})
    );
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(c.database())
                .create_if_missing(true),
        )
        .await
        .unwrap();
    sqlx::raw_sql("ALTER TABLE slice_generations RENAME TO unavailable")
        .execute(&db)
        .await
        .unwrap();
    db.close().await;
    assert_eq!(
        host.request(Method::GET, &path, Value::Null, 503).await,
        json!({"code":"store_unavailable"})
    );
    // The schema fault can also stop a background service before shutdown.
    host.exit(true).await;
}

async fn one_project_case() -> Case {
    one_project_case_with_base(|_| {}).await
}

async fn one_project_case_with_base(setup: impl FnOnce(&Path)) -> Case {
    let graph = json!({"slices":[{"id":"api","project_id":API,"title":"API",
        "objective":"Check the result","depends_on":[]}]});
    let c = case_with_base(&graph.to_string(), setup).await;
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(c.database())
                .create_if_missing(true),
        )
        .await
        .unwrap();
    sqlx::query("DELETE FROM mission_members WHERE project_id<>?")
        .bind(API)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM exploration_projects WHERE project_id<>?")
        .bind(API)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM projects WHERE project_id<>?")
        .bind(API)
        .execute(&db)
        .await
        .unwrap();
    db.close().await;
    c
}

#[tokio::test]
async fn orchestration_max_requires_a_check_committed_at_the_mission_pin() {
    for (script, blocker) in [
        (None, Some("contract_freeze_check_required")),
        (Some("later.sh"), Some("contract_freeze_check_unavailable")),
        (Some("check.sh"), None),
    ] {
        let c = one_project_case_with_base(|repo| {
            fs::write(repo.join("check.sh"), "#!/bin/sh\nexit 0\n").unwrap();
            git(repo, &["add", "check.sh"]);
            git(repo, &["commit", "-qm", "pin verification script"]);
        })
        .await;
        let repo = c.0.join("API");
        fs::write(repo.join("later.sh"), "#!/bin/sh\nexit 0\n").unwrap();
        git(&repo, &["add", "later.sh"]);
        git(&repo, &["commit", "-qm", "add another check after pin"]);
        let host = Host::start(&c).await;
        let mut save = fixture("specify/save-spec");
        save["request_id"] = json!(id());
        if let Some(script) = script {
            save["content"]["verification_check"] = json!({"script":script});
        }
        host.request(Method::PUT, &format!("{MISSION}/specification"), save, 201)
            .await;
        let submission = id();
        submit_orchestration(&c, &submission).await;
        let plan = host.get("orchestration/submission").await;
        assert_eq!(plan["max_blocker"].as_str(), blocker);
        assert!(plan["modes"]["dag"].is_object());
        let preview = host.get("build-preview").await;
        let reply = host
            .request(
                Method::POST,
                &format!("{MISSION}/build"),
                approval(preview["projects"].clone(), Some(&submission), Some("max")),
                if blocker.is_some() { 422 } else { 202 },
            )
            .await;
        if let Some(blocker) = blocker {
            assert_eq!(reply["code"], blocker);
            let db = database(&c).await;
            let approvals: i64 = sqlx::query_scalar("SELECT count(*) FROM build_authorizations")
                .fetch_one(&db)
                .await
                .unwrap();
            assert_eq!(approvals, 0);
            db.close().await;
        }
        host.exit(false).await;
    }
}

#[tokio::test]
async fn orchestration_max_approves_a_reviewed_mission_worktree_check() {
    let c = one_project_case().await;
    let repo = c.0.join("API");
    let base = git(&repo, &["rev-parse", "HEAD"]);
    let host = Host::start(&c).await;
    let turn = |text| json!({"request_id":id(),"text":text,"selection":null});
    let route = format!("{MISSION}/turns");
    let initial = host
        .request(Method::POST, &route, turn("Inspect the Mission."), 202)
        .await;
    host.poll_route("conversation", |doc| {
        doc["turns"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["turn_id"] == initial["turn_id"] && row["status"] == "completed")
    })
    .await;

    let script = "#!/bin/sh\ntest -f source.txt\n";
    let path = c.worktrees().join(API).join("check.sh");
    fs::write(&path, script).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(repo.join("contract.md"), "# Shared contract\n").unwrap();
    fs::write(
        c.0.join("leader-script.js"),
        r##"return await specify.propose({
            markdown: "# Verify the shared contract", projects: [],
            verification_check: {script: "check.sh", source: "mission_worktree"},
            references: [{
                id: "contract",
                source: {kind: "project", project_id: "33333333-3333-4333-8333-333333333333", path: "contract.md"},
                purpose: "context", audience_project_ids: [], input: {kind: "worktree"}
            }]
        });"##,
    ).unwrap();
    host.request(Method::POST, &route, turn("Stage the Mission check."), 202)
        .await;
    host.poll_route("specification", |doc| doc["current"]["revision"] == 1)
        .await;
    fs::remove_file(c.0.join("leader-script.js")).unwrap();
    let saved = host.get("specification/revisions/1/references").await;
    assert_eq!(saved["verification_check_snapshot"]["text"], script);
    let digest = format!("{:x}", Sha256::digest(script));
    assert_eq!(saved["verification_check_snapshot"]["sha256"], digest);

    let content = host.get("specification").await["current"]["content"].clone();
    let save_route = format!("{MISSION}/specification");
    let mut edited = json!({
        "request_id": id(), "expected_revision": 1, "content": content
    });
    edited["content"]["verification_check"]["script"] = json!("other.sh");
    assert_eq!(
        host.request(Method::PUT, &save_route, edited.clone(), 422)
            .await,
        json!({"code":"contract_freeze_check_snapshot_missing"})
    );
    // An unrelated edit inherits the saved review even if the source changed.
    fs::write(&path, "#!/bin/sh\nexit 71\n").unwrap();
    edited["request_id"] = json!(id());
    edited["content"]["verification_check"]["script"] = json!("check.sh");
    edited["content"]["markdown"] = json!("Check the reviewed contract");
    assert_eq!(
        host.request(Method::PUT, &save_route, edited, 201).await["revision"],
        2
    );
    assert_eq!(
        host.get("specification/revisions/2/references").await,
        saved
    );
    fs::write(&path, script).unwrap();

    git(&repo, &["commit", "--allow-empty", "-qm", "main advanced"]);
    let submission = id();
    let mut plan = orchestration_plan(&submission);
    plan["revision"] = json!(2);
    insert_orchestration(&c, &submission, plan).await;
    assert!(host.get("orchestration/submission").await["max_blocker"].is_null());
    let preview = host.get("build-preview").await;
    assert_eq!(preview["projects"][0]["base_commit"], base);
    let mut body = approval(preview["projects"].clone(), Some(&submission), Some("max"));
    body["specification_revision"] = json!(2);
    if let Some(pins) = preview.get("specify_commits") {
        body["specify_commits"] = pins.clone();
    }

    fs::write(&path, "#!/bin/sh\nexit 71\n").unwrap();
    assert_eq!(
        host.get("orchestration/submission").await["max_blocker"],
        "contract_freeze_check_snapshot_stale"
    );
    let build_route = format!("{MISSION}/build");
    assert_eq!(
        host.request(
            Method::GET,
            &format!("{MISSION}/build-preview"),
            Value::Null,
            422
        )
        .await,
        json!({"code":"contract_freeze_check_snapshot_stale"})
    );
    assert_eq!(
        host.request(Method::POST, &build_route, body.clone(), 422)
            .await,
        json!({"code":"contract_freeze_check_snapshot_stale"})
    );
    let db = database(&c).await;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM build_authorizations")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 0);
    fs::write(&path, script).unwrap();
    host.request(Method::POST, &build_route, body, 202).await;
    let approved_digest: String =
        sqlx::query_scalar("SELECT verification_check_sha256 FROM build_authorizations")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(approved_digest, digest);
    db.close().await;
    host.poll_route("build", |doc| {
        assert_ne!(doc["status"], "failed", "{doc}");
        doc["status"] == "ready"
    })
    .await;
    assert_eq!(
        git(path.parent().unwrap(), &["show", "HEAD:check.sh"]),
        script.trim_end()
    );
    assert_eq!(
        git(path.parent().unwrap(), &["show", "HEAD:contract.md"]),
        "# Shared contract"
    );
    host.exit(false).await;
}

#[tokio::test]
async fn approved_sequential_plan_starts_one_builder_with_the_reviewed_checklist() {
    let c = one_project_case().await;
    let repo = c.0.join("API");
    let mission_base = git(&repo, &["rev-parse", "HEAD"]);
    let bin = provision_worker(&c);
    fs::write(bin.join("hold-initial"), "").unwrap();
    let host = Host::start(&c).await;
    save_specification(&host).await;
    let submission = id();
    let mut plan = orchestration_plan(&submission);
    plan["modes"]["seq"]["builder"]["agent_id"] = json!("mistral-vibe");
    insert_orchestration(&c, &submission, plan).await;
    fs::write(
        c.0.join("orchestration-launch.js"),
        r#"return await orchestration.launch({handoffs:[{
            step_id:"builder",objective:"Follow the reviewed checklist.",
            reference_ids:[],todos:[],acceptance_checks:["Check the contract"]
        }]});"#,
    )
    .unwrap();
    git(&repo, &["commit", "--allow-empty", "-qm", "main advanced"]);
    let preview = host.get("build-preview").await;
    assert_eq!(preview["projects"][0]["base_commit"], mission_base);
    host.request(
        Method::POST,
        &format!("{MISSION}/build"),
        approval(preview["projects"].clone(), Some(&submission), Some("seq")),
        202,
    )
    .await;
    let graph = host
        .poll(|row| {
            assert_ne!(row["graph_state"], "failed", "{}", host.diagnostics());
            row["graph_state"] == "ready" && bin.join("sent").is_file()
        })
        .await;
    let [builder] = graph["slices"].as_array().unwrap().as_slice() else {
        panic!("Expected one Builder: {graph}");
    };
    assert_eq!(builder["id"], "builder");
    assert_eq!(builder["todos"][0]["id"], "read");
    assert_eq!(builder["todos"][0]["text"], "Read the contract");
    assert_eq!(builder["todos"][0]["required"], true);
    assert_eq!(builder["todos"][0]["status"], "pending");
    assert_eq!(
        git(&c.worktrees().join(API), &["rev-parse", "HEAD"]),
        mission_base
    );
    assert_eq!(
        builder["worker_selection"],
        json!({"agent_id":"mistral-vibe","model":"large","source":"slice","frozen":true})
    );
    assert_eq!(
        fs::read_to_string(bin.join("tasks"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    fs::remove_file(bin.join("hold-initial")).unwrap();
    host.exit(false).await;
}

#[tokio::test]
async fn approved_dag_withholds_the_dependent_while_the_first_worker_is_running() {
    let c = one_project_case().await;
    let bin = provision_worker(&c);
    fs::write(bin.join("hold-initial"), "").unwrap();
    let host = Host::start(&c).await;
    save_specification(&host).await;
    let submission = id();
    let mut plan = orchestration_plan(&submission);
    let steps = plan["modes"]["dag"]["steps"].as_array_mut().unwrap();
    steps[0]["agent"]["agent_id"] = json!("mistral-vibe");
    let mut dependent = steps[0].clone();
    dependent["id"] = json!("consumer");
    dependent["title"] = json!("Consumer");
    dependent["depends_on"] = json!(["api"]);
    steps[1]["depends_on"] = json!(["consumer"]);
    steps.insert(1, dependent);
    insert_orchestration(&c, &submission, plan).await;
    fs::write(
        c.0.join("orchestration-launch.js"),
        r#"return await orchestration.launch({handoffs:["api", "consumer"].map(step_id => ({
            step_id, objective:"Implement the reviewed slice.", reference_ids:[], todos:[],
            acceptance_checks:["Check the contract"]
        }))});"#,
    )
    .unwrap();
    let preview = host.get("build-preview").await;
    host.request(
        Method::POST,
        &format!("{MISSION}/build"),
        approval(preview["projects"].clone(), Some(&submission), Some("dag")),
        202,
    )
    .await;
    let graph = host
        .poll(|row| {
            assert_ne!(row["graph_state"], "failed", "{}", host.diagnostics());
            row["graph_state"] == "ready" && bin.join("sent").is_file()
        })
        .await;
    let [api, consumer] = graph["slices"].as_array().unwrap().as_slice() else {
        panic!("Expected two Work Slices: {graph}");
    };
    assert_eq!(api["id"], "api");
    assert!(api["attempt"].is_object());
    assert_eq!(consumer["id"], "consumer");
    assert_eq!(consumer["depends_on"], json!(["api"]));
    assert!(consumer["attempt"].is_null());
    fs::remove_file(bin.join("hold-initial")).unwrap();
    host.exit(false).await;
}

#[tokio::test]
async fn worker_chat_restarts_on_the_same_attempt_then_finishes_into_verify() {
    let c = one_project_case().await;
    let bin = provision_worker(&c);
    fs::write(bin.join("hold-initial"), "").unwrap();
    let host = Host::start(&c).await;
    host.build().await;
    host.poll_route("workers", |row| {
        let worker = &row["workers"][0];
        assert!(
            worker["error_code"].is_null(),
            "{worker}\n{}\n{}",
            fs::read_to_string(bin.join("worker-error")).unwrap_or_default(),
            host.diagnostics(),
        );
        bin.join("sent").exists()
    })
    .await;

    let part = "work-slices/api/chat";
    let route = format!("{MISSION}/{part}");
    let original = host.get(part).await;
    let attempt = original["attempt_id"].clone();
    assert_eq!(original["can_send"], true);
    let message = json!({"request_id":id(),"attempt_id":attempt,"text":"Run a focused check."});
    let queued = host
        .request(
            Method::POST,
            &format!("{route}/messages"),
            message.clone(),
            202,
        )
        .await;
    assert_eq!(queued["status"], "queued");
    fs::remove_file(bin.join("hold-initial")).unwrap();

    let first = host
        .poll_route(part, |chat| chat["messages"][0]["status"] == "replied")
        .await;
    assert_eq!(first["attempt_id"], attempt);
    assert_eq!(first["replies"].as_array().unwrap().len(), 2);
    assert_eq!(first["replies"][1]["message_sequence"], queued["sequence"]);
    assert_eq!(host.get("lifecycle").await["phase"], "build");

    host.exit(true).await;
    let host = Host::start(&c).await;
    let reopened = host.get(part).await;
    assert_eq!(reopened["attempt_id"], attempt);
    assert_eq!(reopened["replies"], first["replies"]);
    assert_eq!(reopened["can_send"], false);
    let replay = host
        .request(Method::POST, &format!("{route}/messages"), message, 200)
        .await;
    assert_eq!(replay["sequence"], queued["sequence"]);
    host.request(
        Method::POST,
        &format!("{MISSION}/resume-all"),
        json!({"request_id":id()}),
        202,
    )
    .await;
    host.poll_route(part, |chat| chat["can_send"] == true).await;
    fs::write(
        c.0.join("answer"),
        r#"{"verdict":"passed","summary":"The API result is consistent."}"#,
    )
    .unwrap();
    host.request(
        Method::POST,
        &format!("{route}/finish"),
        json!({"request_id":id(),"attempt_id":attempt}),
        202,
    )
    .await;
    host.poll_route("lifecycle", |state| state["phase"] == "in_review")
        .await;
    let finished = host.get(part).await;
    assert_eq!(finished["chat_state"], "closed");
    assert_eq!(finished["replies"], first["replies"]);
    let tasks = fs::read_to_string(bin.join("tasks")).unwrap();
    let calls = tasks
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(calls.len(), 2, "finish must not launch the Worker");
    assert_eq!(calls[0]["attempt"], calls[1]["attempt"]);
    assert_eq!(calls[1]["worker_chat"]["current"]["text"], queued["text"]);
    host.exit(false).await;
}

#[tokio::test]
async fn worker_failure_gets_one_read_only_leader_recommendation() {
    let c = one_project_case().await;
    let bin = provision_worker(&c);
    fs::write(bin.join("hold-initial"), "").unwrap();
    fs::write(bin.join("fail-turn"), "").unwrap();
    let host = Host::start(&c).await;
    host.build().await;
    host.poll_route("workers", |row| {
        let worker = &row["workers"][0];
        assert!(
            worker["error_code"].is_null(),
            "{worker}\n{}\n{}",
            fs::read_to_string(bin.join("worker-error")).unwrap_or_default(),
            host.diagnostics(),
        );
        bin.join("sent").exists()
    })
    .await;
    let snapshot = host.get("work-slices").await;
    let attempt = snapshot["slices"][0]["attempt"]["attempt_id"]
        .as_str()
        .unwrap();
    let part = format!("work-slices/api/attempts/{attempt}/recovery");
    assert_eq!(host.get(&part).await["state"], "none");
    let advice = json!({"action":"retry","reason":"The worker protocol ended unexpectedly.",
        "suggested_direction":"Run the focused API checks again."});
    fs::write(c.0.join("answer"), advice.to_string()).unwrap();
    fs::remove_file(bin.join("hold-initial")).unwrap();

    let notice = host
        .poll_route(&part, |value| value["state"] == "ready")
        .await;
    assert_eq!(notice["advice"], advice);
    assert_eq!(
        host.get("work-slices").await["slices"][0]["worker_blocker"],
        "protocol_error"
    );
    assert_eq!(
        fs::read_to_string(bin.join("tasks"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    let prompts = c.prompts();
    assert_eq!(prompts.len(), 2);
    assert!(
        prompts[1]["params"]["prompt"]
            .to_string()
            .contains("protocol_error")
    );

    host.exit(true).await;
    let host = Host::start(&c).await;
    let reopened = host.get(&part).await;
    // A startup audit can invalidate the frozen phase. Neither outcome
    // may dispatch the recommendation a second time.
    let mut stale = json!({"attempt_id":attempt,"state":"stale","advice":null});
    if let Some(attempts) = notice.get("assessment_attempts") {
        stale["assessment_attempts"] = attempts.clone();
    }
    assert!(reopened == notice || reopened == stale, "{reopened}");
    assert_eq!(c.prompts().len(), 2);
    host.exit(false).await;
}

#[tokio::test]
async fn leader_takeover_fences_worker_finishes_slice_and_runs_fresh_verify() {
    let c = one_project_case().await;
    let bin = provision_worker(&c);
    fs::write(bin.join("hold-initial"), "").unwrap();
    fs::write(bin.join("fail-turn"), "").unwrap();
    let host = Host::start(&c).await;
    host.build().await;
    host.poll_route("workers", |row| {
        let worker = &row["workers"][0];
        assert!(
            worker["error_code"].is_null(),
            "{worker}\n{}\n{}",
            fs::read_to_string(bin.join("worker-error")).unwrap_or_default(),
            host.diagnostics(),
        );
        bin.join("sent").exists()
    })
    .await;

    let snapshot = host.get("work-slices").await;
    let attempt = snapshot["slices"][0]["attempt"]["attempt_id"]
        .as_str()
        .unwrap()
        .to_owned();
    // Simulate partial Worker work left behind in the Worker's worktree before failing.
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(c.database())
                .create_if_missing(true),
        )
        .await
        .unwrap();
    let worker_cwd: String =
        sqlx::query_scalar("SELECT path FROM lifecycle_worker_attempts WHERE attempt_id=?")
            .bind(&attempt)
            .fetch_one(&db)
            .await
            .unwrap();
    db.close().await;
    fs::write(
        PathBuf::from(&worker_cwd).join("partial.txt"),
        "worker-partial\n",
    )
    .unwrap();
    let recovery_route = format!("work-slices/api/attempts/{attempt}/recovery");
    let advice = json!({
        "action": "ask_user",
        "reason": "The worker stopped after writing partial.txt.",
        "suggested_direction": "Take over the small remaining change."
    });
    fs::write(c.0.join("answer"), advice.to_string()).unwrap();
    fs::remove_file(bin.join("hold-initial")).unwrap();
    host.poll_route(&recovery_route, |v| v["state"] == "ready")
        .await;

    // Switch Build permission mode to accept_edits so the Leader's file edits auto-execute.
    host.request(
        Method::PUT,
        &format!("{MISSION}/workers/permission-mode"),
        json!({"request_id": id(), "permission_mode": "accept_edits"}),
        202,
    )
    .await;

    // Leader script: take over failed Worker slice, verify preserved partial.txt, confirm
    // retry is blocked while taken over, finish the slice, and complete takeover.
    let leader_script = r#"
const taken = await work_slice.manage({
    slice_id: "api",
    action: "take_over",
    reason: "Worker failed after partial progress; finishing small remainder directly"
});
if (!taken.taken_over || taken.project !== "slice:api" || taken.owner_kind !== "leader") {
    throw Error("unexpected take_over receipt: " + JSON.stringify(taken));
}
let partial;
try {
    partial = await read({ project: taken.project, path: "partial.txt" });
} catch (err) {
    throw Error("read_failed: " + JSON.stringify({ message: err.message, code: err.code, details: err.details }));
}
if (!partial.content.includes("worker-partial")) {
    throw Error("missing preserved worker file: " + JSON.stringify(partial));
}
const blockedRetry = await work_slice.manage({ slice_id: "api", action: "retry" });
if (blockedRetry.error !== "blocked" || blockedRetry.reason !== "leader_takeover_active") {
    throw Error("expected retry to be blocked during takeover: " + JSON.stringify(blockedRetry));
}
const statusDuring = await orchestration.status({});
const apiSlice = statusDuring.slices.find((s) => s.id === "api");
if (!apiSlice || apiSlice.owner_kind !== "leader" || apiSlice.takeover.state !== "active") {
    throw Error("unexpected status during takeover: " + JSON.stringify(apiSlice));
}
await write({
    project: taken.project,
    path: "leader_finished.txt",
    content: "finished-by-leader\n"
});
const done = await work_slice.manage({
    slice_id: "api",
    action: "complete_takeover",
    summary: "Finished remaining work on api slice after Worker failure",
    checks: [{ command: "true", exit_code: 0 }]
});
if (!done.completed || !done.integration_queued || done.owner_kind !== "leader") {
    throw Error("unexpected complete_takeover receipt: " + JSON.stringify(done));
}
return "takeover_complete:" + done.result_commit;
"#;
    fs::write(c.0.join("leader-script.js"), leader_script).unwrap();
    fs::write(
        c.0.join("answer"),
        r#"{"verdict":"passed","summary":"Leader takeover result verified."}"#,
    )
    .unwrap();

    // Send a human message to the Build Leader to execute the takeover turn.
    let turn = host
        .request(
            Method::POST,
            &format!("{MISSION}/turns"),
            json!({
                "request_id": id(),
                "text": "Take over the failed api slice and finish it.",
                "selection": null
            }),
            202,
        )
        .await;
    let turn_id = turn["turn_id"].as_str().unwrap().to_owned();
    host.poll_route("conversation", |doc| {
        doc["turns"]
            .as_array()
            .and_then(|arr| arr.iter().find(|t| t["turn_id"] == turn_id))
            .is_some_and(|t| {
                assert_ne!(
                    t["status"],
                    "failed",
                    "leader turn failed: {t}\n{}",
                    host.diagnostics()
                );
                t["status"] == "completed"
            })
    })
    .await;
    assert!(
        !c.0.join("script-error").exists(),
        "Leader script error: {}\n{}",
        fs::read_to_string(c.0.join("script-error")).unwrap_or_default(),
        host.diagnostics()
    );
    fs::remove_file(c.0.join("leader-script.js")).unwrap();

    // A late Worker retry HTTP command against the fenced attempt must be rejected.
    host.request(
        Method::POST,
        &format!("{MISSION}/workers/{attempt}/retry"),
        json!({"request_id": id()}),
        409,
    )
    .await;

    // Host integrates the Leader-finished slice and runs fresh Verify before entering in_review.
    host.poll_route("lifecycle", |state| state["phase"] == "in_review")
        .await;

    // Confirm the integrated Mission branch contains BOTH the Worker's preserved partial file
    // and the Leader's finishing edit, and no second Worker attempt was spawned.
    let mission_id = MISSION.rsplit('/').next().unwrap();
    let mission_branch = format!("sakti/m/{mission_id}/{API}");
    let partial_blob = git(
        &c.0.join("API"),
        &["show", &format!("{mission_branch}:partial.txt")],
    );
    let finished_blob = git(
        &c.0.join("API"),
        &["show", &format!("{mission_branch}:leader_finished.txt")],
    );
    assert_eq!(partial_blob, "worker-partial");
    assert_eq!(finished_blob, "finished-by-leader");
    assert_eq!(
        fs::read_to_string(bin.join("tasks"))
            .unwrap()
            .lines()
            .count(),
        1,
        "takeover must not spawn a second Worker attempt"
    );
    host.exit(false).await;
}
