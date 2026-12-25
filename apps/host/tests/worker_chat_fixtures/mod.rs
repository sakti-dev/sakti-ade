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
use std::{fs, future::poll_fn, path::PathBuf, time::Duration};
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
        "../../../../tests/fixtures/protocol/worker-chat/cases.json"
    ))
    .unwrap()
}

pub async fn connect(file: &std::path::Path) -> SqlitePool {
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(file)
                .create_if_missing(true)
                .foreign_keys(true)
                .busy_timeout(Duration::from_secs(5)),
        )
        .await
        .unwrap()
}

async fn install_v12(db: &SqlitePool) {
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
        include_str!("../fixtures/schema/selection.sql"),
        "PRAGMA user_version=12;",
    ] {
        sqlx::raw_sql(ddl).execute(db).await.unwrap();
    }
}

async fn seed(db: &SqlitePool) {
    sqlx::query("INSERT INTO projects VALUES(?,'test','/repo','/repo/.git')")
        .bind(P)
        .execute(db)
        .await
        .unwrap();
    let member = json!({
        "project_id":P, "name":"test", "base_branch":"refs/heads/main",
        "base_commit":"a".repeat(40)
    });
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
        sqlx::query("INSERT INTO mission_members VALUES(?,0,?,?)")
            .bind(mid)
            .bind(P)
            .bind(member.to_string())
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
    let content = json!({"markdown":"implement tests","projects":[]});
    let revision = json!({
        "mission_id":mid,"revision":1,"origin":"user",
        "source_turn_id":null,"content":content
    });
    sqlx::query("INSERT INTO specify_revisions VALUES(?,1,'user',NULL,?)")
        .bind(mid)
        .bind(content.to_string())
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO specify_approvals VALUES(?,1)")
        .bind(mid)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO build_authorizations(build_id,mission_id,revision,specification,state,error) VALUES(?,?,1,?,'ready',NULL)")
        .bind(bid)
        .bind(mid)
        .bind(revision.to_string())
        .execute(db)
        .await
        .unwrap();
    let location = json!({"root":"/repo","common":"/repo/.git","root_id":"a","common_id":"b"});
    sqlx::query(
        "INSERT INTO build_members VALUES(?,?,'refs/heads/main',?,?,?,'dir','/tree','ready',NULL)",
    )
    .bind(bid)
    .bind(P)
    .bind("a".repeat(40))
    .bind(format!("sakti/m/{mid}/{P}"))
    .bind(location.to_string())
    .execute(db)
    .await
    .unwrap();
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
    sqlx::query(
        "INSERT INTO lifecycle_worker_attempts VALUES(?,?,?,?,?,?,?,'dir',?,1,'ask_for_approval',?)",
    )
    .bind(aid)
    .bind(bid)
    .bind(slice)
    .bind(P)
    .bind("a".repeat(40))
    .bind(format!("sakti/w/{mid}/{aid}"))
    .bind(format!("/{SECRET}/{aid}"))
    .bind(state)
    .bind(error)
    .execute(db)
    .await
    .unwrap();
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

pub struct Fixture {
    pub root: PathBuf,
    pub db: SqlitePool,
    pub app: Router,
}

impl Fixture {
    pub async fn v12() -> Self {
        let root = std::env::temp_dir().join(format!("sakti-chat-{}", id()));
        fs::create_dir(&root).unwrap();
        let db = connect(&root.join("host.sqlite3")).await;
        install_v12(&db).await;
        seed(&db).await;
        graph(&db, M, B).await;
        let app = crate::worker_chat::router(root.clone());
        Self { root, db, app }
    }

    pub async fn new() -> Self {
        let root = std::env::temp_dir().join(format!("sakti-chat-{}", id()));
        fs::create_dir(&root).unwrap();
        let path = root.join("host.sqlite3");
        fs::File::create_new(&path).unwrap();
        crate::db::migrate::prepare(&path).await.unwrap();
        let db = connect(&path).await;
        seed(&db).await;
        graph(&db, M, B).await;
        let app = crate::worker_chat::router(root.clone());
        Self { root, db, app }
    }

    pub async fn migrate(&self) {
        assert_eq!(self.count("PRAGMA user_version").await, 12);
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await.unwrap();
        sqlx::raw_sql(include_str!("../fixtures/schema/chat.sql"))
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::raw_sql("PRAGMA user_version=13")
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    pub async fn prepared() -> Self {
        let f = Self::new().await;
        reserve(&f.db, "api", A, None).await;
        worker(&f.db, B, "api", A, "prepared", None).await;
        bind(&f.db, "api", A).await;
        f
    }

    pub async fn retry(&self) {
        sqlx::query("DELETE FROM slice_attempts WHERE attempt_id=?")
            .bind(A)
            .execute(&self.db)
            .await
            .unwrap();
        reserve(&self.db, "api", OTHER, None).await;
        worker(&self.db, B, "api", OTHER, "prepared", None).await;
        bind(&self.db, "api", OTHER).await;
        sqlx::query("UPDATE lifecycle_worker_attempts SET state='failed' WHERE attempt_id=?")
            .bind(A)
            .execute(&self.db)
            .await
            .unwrap();
    }

    pub async fn run(&self, generation: u32, text: &str, active: bool) -> String {
        let op = id();
        sqlx::query("INSERT INTO worker_runs VALUES(?,?,?,'dispatched',?,NULL,NULL,?)")
            .bind(&op)
            .bind(A)
            .bind(generation)
            .bind(!active)
            .bind(text)
            .execute(&self.db)
            .await
            .unwrap();
        sqlx::query("UPDATE lifecycle_worker_attempts SET version=?,state=? WHERE attempt_id=?")
            .bind(if active { generation } else { generation + 1 })
            .bind(if active { "running" } else { "prepared" })
            .bind(A)
            .execute(&self.db)
            .await
            .unwrap();
        sqlx::query("UPDATE worker_control SET safe=? WHERE attempt_id=?")
            .bind(!active)
            .bind(A)
            .execute(&self.db)
            .await
            .unwrap();
        op
    }

    pub async fn original(&self) {
        self.run(2, "The previous check failed.", false).await;
    }

    pub async fn claim(&self, op: &str, status: &str) {
        sqlx::query("UPDATE worker_chat_messages SET status=?,operation_id=? WHERE request_id=?")
            .bind(status)
            .bind(op)
            .bind(R)
            .execute(&self.db)
            .await
            .unwrap();
    }

    pub async fn batch(&self, sql: &'static str) {
        sqlx::raw_sql(sql).execute(&self.db).await.unwrap();
    }

    pub async fn count(&self, sql: &'static str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(&self.db).await.unwrap()
    }

    pub async fn request(
        &self,
        method: &str,
        path: &str,
        mime: &str,
        body: impl Into<Body>,
    ) -> (u16, Value) {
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
            .header("content-type", mime)
            .body(body.into())
            .unwrap();
        let res = call(self.app.clone(), req).await.unwrap();
        assert_eq!(res.headers()["cache-control"], "no-store");
        let code = res.status().as_u16();
        let raw = to_bytes(res.into_body(), 2 * 1024 * 1024).await.unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains(SECRET));
        if method == "HEAD" {
            assert!(raw.is_empty());
            return (code, Value::Null);
        }
        (code, serde_json::from_slice(&raw).unwrap())
    }

    pub async fn get(&self, path: &str) -> Value {
        let (code, body) = self.request("GET", path, "", Body::empty()).await;
        assert_eq!(code, 200, "{path}: {body}");
        body
    }

    pub async fn post(&self, action: &str, body: Value) -> (u16, Value) {
        self.request(
            "POST",
            &format!("{}/{action}", chat()),
            "application/json; charset=utf-8",
            body.to_string(),
        )
        .await
    }

    pub async fn check(&self, index: usize) {
        let row = &cases()[index];
        let (code, body) = self
            .request(
                row["method"].as_str().unwrap(),
                row["path"].as_str().unwrap(),
                "application/json",
                if row["request_body"].is_null() {
                    String::new()
                } else {
                    row["request_body"].to_string()
                },
            )
            .await;
        assert_eq!(code as u64, row["status"].as_u64().unwrap(), "{row}");
        let mut expected = row["response_body"].clone();
        let attempt = expected["attempt_id"].as_str().map(str::to_owned);
        if let Some(attempt) = attempt
            && let Some(replies) = expected.get_mut("replies").and_then(Value::as_array_mut)
        {
            for reply in replies {
                let operation: String = sqlx::query_scalar(
                    "SELECT operation_id FROM worker_runs WHERE attempt_id=? AND generation=?",
                )
                .bind(&attempt)
                .bind(reply["generation"].as_u64().unwrap() as i64)
                .fetch_one(&self.db)
                .await
                .unwrap();
                reply["operation_id"] = json!(operation);
            }
        }
        assert_eq!(body, expected, "{}", row["name"]);
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub fn chat() -> String {
    format!("/v1/missions/{M}/work-slices/api/chat")
}

pub fn send(aid: &str, rid: &str, text: &str) -> Value {
    json!({"attempt_id":aid,"request_id":rid,"text":text})
}

pub fn finish() -> Value {
    json!({"attempt_id":A,"request_id":F})
}

pub fn error(status: u16, code: &str) -> (u16, Value) {
    (status, json!({"code":code}))
}
