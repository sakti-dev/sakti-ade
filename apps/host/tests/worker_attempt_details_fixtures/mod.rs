//! Seed actual Host tables without running scheduler, Git, or providers.
use crate::{mission_verify, worker_execution};
use axum::{
    Router, ServiceExt,
    body::{Body, to_bytes},
    http::Request,
};
use reylo::sqlx::{
    self, SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use serde_json::{Value, json};
use std::{fs, future::poll_fn, path::PathBuf};
use uuid::Uuid;

pub const M: &str = "11111111-1111-4111-8111-111111111111";
pub const B: &str = "22222222-2222-4222-8222-222222222222";
pub const A: &str = "33333333-3333-4333-8333-333333333333";
pub const R: &str = "44444444-4444-4444-8444-444444444444";
pub const F: &str = "55555555-5555-4555-8555-555555555555";
pub const P: &str = "66666666-6666-4666-8666-666666666666";
pub const N: &str = "77777777-7777-4777-8777-777777777777";
pub const OTHER: &str = "88888888-8888-4888-8888-888888888888";
pub const SECRET: &str = "PRIVATE_FIXTURE_ONLY";
pub const SELECTED: &str = r#"{"profile_id":null,"configuration":{"agent_id":"pi","model":null,"options":{"thought_level":"PRIVATE_FIXTURE_ONLY"}}}"#;

pub fn id() -> String {
    Uuid::new_v4().to_string()
}

pub fn cases() -> Vec<Value> {
    serde_json::from_str(include_str!(
        "../../../../tests/fixtures/protocol/worker-attempt-details/cases.json"
    ))
    .unwrap()
}

pub fn blockers() -> String {
    format!("/v1/missions/{M}/worker-blockers")
}

pub fn history() -> String {
    format!("/v1/missions/{M}/work-slices/desktop/attempts")
}

pub fn detail(attempt: &str) -> String {
    format!("{}/{attempt}", history())
}

pub async fn connect(file: &std::path::Path) -> SqlitePool {
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(file)
                .create_if_missing(true),
        )
        .await
        .unwrap()
}

pub async fn seed(db: &SqlitePool) {
    for ddl in [
        "PRAGMA foreign_keys=ON;",
        include_str!("../fixtures/schema/plan.sql"),
        "CREATE UNIQUE INDEX only_one_running ON plan_turns(status) WHERE status='running';",
        include_str!("../fixtures/schema/explorations.sql"),
        "DROP TABLE plan_turn_projects;",
        include_str!("../fixtures/schema/agents.sql"),
        include_str!("../fixtures/schema/missions.sql"),
        include_str!("../fixtures/schema/delivery-gate.sql"),
        include_str!("../fixtures/schema/specify.sql"),
        include_str!("../fixtures/schema/build.sql"),
        include_str!("../fixtures/schema/work-slices.sql"),
        include_str!("../fixtures/schema/diffs.sql"),
        include_str!("../fixtures/schema/lifecycle.sql"),
        worker_execution::SCHEMA,
        include_str!("../fixtures/schema/integration.sql"),
        mission_verify::SCHEMA,
        include_str!("../fixtures/schema/merge.sql"),
        include_str!("../fixtures/schema/resumes.sql"),
        worker_execution::restricted::SCHEMA,
        "PRAGMA user_version=11;",
    ] {
        sqlx::raw_sql(ddl).execute(db).await.unwrap();
    }
    for mid in [M, N] {
        sqlx::query("INSERT INTO mission_proposals VALUES(NULL,?1,?1,1)")
            .bind(mid)
            .execute(db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO mission_revisions VALUES(?1,1,'{}','[]')")
            .bind(mid)
            .execute(db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO mission_approvals VALUES(NULL,?1,?1,1,?1,'{}',?2)")
            .bind(mid)
            .bind(SELECTED)
            .execute(db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO mission_members VALUES(?,0,?,'{}')")
            .bind(mid)
            .bind(P)
            .execute(db)
            .await
            .unwrap();
    }
}

pub async fn graph(db: &SqlitePool, mid: &str, bid: &str) {
    sqlx::query("INSERT INTO mission_delivery_gate VALUES(?,1,1,?)")
        .bind(mid)
        .bind(bid)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO build_authorizations VALUES(?,?,1,'{}','ready',NULL)")
        .bind(bid)
        .bind(mid)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO build_members VALUES(?,?,'refs/heads/main',?,?,'{}','dir','/tree','ready',NULL)")
    .bind(bid)
    .bind(P)
    .bind("a".repeat(40))
    .bind(format!("sakti/m/{mid}/{P}"))
    .execute(db).await.unwrap();
    let slices = ["desktop", "api", "pending"].map(|key| {
        let title = if key == "desktop" {
            "Desktop Worker"
        } else {
            key
        };
        json!({"id":key,"project_id":P,"title":title,"objective":SECRET,"depends_on":[]})
    });
    sqlx::query("INSERT INTO slice_generations VALUES(?,?,'ready',NULL,?)")
        .bind(bid)
        .bind(id())
        .bind(json!({"slices":slices}).to_string())
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO lifecycle_state(build_id,phase,round,version) VALUES(?,'build',1,1)")
        .bind(bid)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO worker_modes VALUES(?,'ask_for_approval')")
        .bind(bid)
        .execute(db)
        .await
        .unwrap();
}

pub async fn reserve(db: &SqlitePool, slice: &str, aid: &str, error: Option<&str>) {
    sqlx::query("INSERT INTO slice_attempts VALUES(?,?,?,?,?,?,?,'dir',?,?)")
        .bind(B)
        .bind(slice)
        .bind(P)
        .bind(aid)
        .bind("a".repeat(40))
        .bind(format!("sakti/w/{M}/{aid}"))
        .bind(format!("/{SECRET}/{aid}"))
        .bind(if error.is_some() {
            "needs_attention"
        } else {
            "prepared"
        })
        .bind(error)
        .execute(db)
        .await
        .unwrap();
}

pub async fn worker(
    db: &SqlitePool,
    bid: &str,
    slice: &str,
    aid: &str,
    state: &str,
    error: Option<&str>,
) {
    let mid = if bid == B { M } else { N };
    sqlx::query("INSERT INTO lifecycle_worker_attempts VALUES(?,?,?,?,?,?,?,'dir',?,1,'ask_for_approval',?)")
    .bind(aid)
    .bind(bid)
    .bind(slice)
    .bind(P)
    .bind("a".repeat(40))
    .bind(format!("sakti/w/{mid}/{aid}"))
    .bind(format!("/{SECRET}/{aid}"))
    .bind(state)
    .bind(error)
    .execute(db).await.unwrap();
    sqlx::query("INSERT INTO worker_control(attempt_id,selection_json) VALUES(?,?)")
        .bind(aid)
        .bind(SELECTED)
        .execute(db)
        .await
        .unwrap();
}

pub async fn bind(db: &SqlitePool, slice: &str, aid: &str) {
    sqlx::query("INSERT OR REPLACE INTO lifecycle_current_workers VALUES(?,?,?,?)")
        .bind(B)
        .bind(slice)
        .bind(P)
        .bind(aid)
        .execute(db)
        .await
        .unwrap();
}

pub async fn run(db: &SqlitePool, aid: &str, generation: u32, error: Option<&str>) -> String {
    let op = id();
    sqlx::query("INSERT INTO worker_runs VALUES(?,?,?,'not_dispatched',1,NULL,?,?)")
        .bind(&op)
        .bind(aid)
        .bind(generation)
        .bind(error)
        .bind(SECRET)
        .execute(db)
        .await
        .unwrap();
    op
}

pub async fn legacy(db: &SqlitePool, aid: &str, op: &str, decision: Option<&str>) {
    let permission = id();
    sqlx::query("INSERT INTO worker_permissions VALUES(?,?,?,?,?,NULL)")
        .bind(&permission)
        .bind(aid)
        .bind(op)
        .bind(SECRET)
        .bind(decision)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("UPDATE worker_control SET permission_id=?,checkpoint=? WHERE attempt_id=?")
        .bind(permission.as_str())
        .bind(SECRET)
        .bind(aid)
        .execute(db)
        .await
        .unwrap();
}

pub async fn failed(db: &SqlitePool) {
    reserve(db, "desktop", A, None).await;
    worker(db, B, "desktop", A, "failed", Some("auth_required")).await;
    bind(db, "desktop", A).await;
}

pub struct Fixture {
    pub root: PathBuf,
    pub db: SqlitePool,
    pub app: Router,
}

impl Fixture {
    pub async fn new() -> Self {
        let root = std::env::temp_dir().join(format!("sakti-detail-{}", id()));
        fs::create_dir(&root).unwrap();
        let db = connect(&root.join("host.sqlite3")).await;
        seed(&db).await;
        let app = crate::worker_attempt_details::router(root.clone());
        Self { root, db, app }
    }

    pub async fn request(&self, method: &str, path: &str, expected: u16) -> Value {
        async fn call<S: ServiceExt<Request<Body>>>(
            mut app: S,
            req: Request<Body>,
        ) -> Result<S::Response, S::Error> {
            poll_fn(|cx| app.poll_ready(cx)).await?;
            app.call(req).await
        }
        let req = Request::builder()
            .uri(path)
            .method(method)
            .body(Body::empty())
            .unwrap();
        let res = call(self.app.clone(), req).await.unwrap();
        assert_eq!(res.status().as_u16(), expected, "{method} {path}");
        assert_eq!(res.headers()["cache-control"], "no-store");
        let raw = to_bytes(res.into_body(), 1024 * 1024).await.unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains(SECRET));
        if method == "HEAD" {
            assert!(raw.is_empty());
            return Value::Null;
        }
        serde_json::from_slice(&raw).unwrap()
    }

    pub async fn get(&self, path: &str) -> Value {
        self.request("GET", path, 200).await
    }

    pub async fn check(&self, index: usize) {
        let row = &cases()[index];
        let body = self
            .request(
                row["method"].as_str().unwrap(),
                row["path"].as_str().unwrap(),
                row["status"].as_u64().unwrap() as u16,
            )
            .await;
        assert_eq!(body, row["response_body"], "{}", row["name"]);
    }

    pub async fn error(&self, path: &str, status: u16, code: &str) {
        assert_eq!(
            self.request("GET", path, status).await,
            json!({"code":code})
        );
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
