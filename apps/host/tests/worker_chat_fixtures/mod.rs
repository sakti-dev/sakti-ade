//! Seed actual Host tables without running scheduler, Git, or providers.
use crate::{mission_lifecycle, mission_verify, worker_execution, worker_integration};
use axum::{
    Router, ServiceExt,
    body::{Body, to_bytes},
    http::Request,
};
use rusqlite::{Connection, params};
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
        "../../../../tests/fixtures/protocol/worker-chat/cases.json"
    ))
    .unwrap()
}

pub fn seed(db: &Connection) {
    for ddl in [
        "PRAGMA foreign_keys=ON;",
        include_str!("../../sql/migrations/001b-plan.sql"),
        "CREATE UNIQUE INDEX only_one_running ON plan_turns(status) WHERE status='running';",
        include_str!("../../sql/migrations/002a-explorations.sql"),
        "DROP TABLE plan_turn_projects;",
        include_str!("../../sql/migrations/003-agents.sql"),
        include_str!("../../sql/migrations/004-missions.sql"),
        include_str!("../../sql/migrations/005-delivery-gate.sql"),
        include_str!("../../sql/migrations/006-specify.sql"),
        include_str!("../../sql/migrations/007-build.sql"),
        include_str!("../../sql/migrations/008-work-slices.sql"),
        include_str!("../../sql/migrations/009-diffs.sql"),
        include_str!("../../sql/migrations/010a-lifecycle.sql"),
        worker_execution::SCHEMA,
        worker_integration::SCHEMA,
        mission_verify::SCHEMA,
        include_str!("../../sql/migrations/010e-merge.sql"),
        mission_lifecycle::SCHEMA,
        worker_execution::restricted::SCHEMA,
        "PRAGMA user_version=11;",
        include_str!("../../sql/migrations/012-selection.sql"),
        "PRAGMA user_version=12;",
    ] {
        db.execute_batch(ddl).unwrap();
    }
    db.execute(
        "INSERT INTO projects VALUES(?,'test','/repo','/repo/.git')",
        [P],
    )
    .unwrap();
    let member = json!({
        "project_id":P, "name":"test", "base_branch":"refs/heads/main",
        "base_commit":"a".repeat(40)
    });
    for mid in [M, N] {
        db.execute("INSERT INTO mission_proposals VALUES(NULL,?1,?1,1)", [mid])
            .unwrap();
        db.execute(
            "INSERT INTO mission_revisions VALUES(?1,1,'{}','[]')",
            [mid],
        )
        .unwrap();
        db.execute(
            "INSERT INTO mission_approvals VALUES(NULL,?1,?1,1,?1,'{}',?2)",
            [mid, SELECTED],
        )
        .unwrap();
        db.execute(
            "INSERT INTO mission_members VALUES(?,0,?,?)",
            params![mid, P, member.to_string()],
        )
        .unwrap();
    }
}

pub fn graph(db: &Connection, mid: &str, bid: &str) {
    db.execute(
        "INSERT INTO mission_delivery_gate VALUES(?,1,1,?)",
        [mid, bid],
    )
    .unwrap();
    let content = json!({"markdown":"implement tests","projects":[]});
    let revision = json!({
        "mission_id":mid,"revision":1,"origin":"user",
        "source_turn_id":null,"content":content
    });
    db.execute(
        "INSERT INTO specify_revisions VALUES(?,1,'user',NULL,?)",
        params![mid, content.to_string()],
    )
    .unwrap();
    db.execute("INSERT INTO specify_approvals VALUES(?,1)", [mid])
        .unwrap();
    db.execute(
        "INSERT INTO build_authorizations VALUES(?,?,1,?,'ready',NULL)",
        params![bid, mid, revision.to_string()],
    )
    .unwrap();
    let location = json!({"root":"/repo","common":"/repo/.git","root_id":"a","common_id":"b"});
    db.execute(
        "INSERT INTO build_members VALUES(?,?,'refs/heads/main',?,?,?,'dir','/tree','ready',NULL)",
        params![
            bid,
            P,
            "a".repeat(40),
            format!("sakti/m/{mid}/{P}"),
            location.to_string()
        ],
    )
    .unwrap();
    let slices = ["desktop", "api", "pending"].map(|key| {
        let title = if key == "desktop" {
            "Desktop Worker"
        } else {
            key
        };
        json!({"id":key,"project_id":P,"title":title,"objective":SECRET,"depends_on":[]})
    });
    db.execute(
        "INSERT INTO slice_generations VALUES(?,?,'ready',NULL,?)",
        params![bid, id(), json!({"slices":slices}).to_string()],
    )
    .unwrap();
    db.execute(
        "INSERT INTO lifecycle_state(build_id,phase,round,version) VALUES(?,'build',1,1)",
        [bid],
    )
    .unwrap();
    db.execute(
        "INSERT INTO worker_modes VALUES(?,'ask_for_approval')",
        [bid],
    )
    .unwrap();
}

pub fn reserve(db: &Connection, slice: &str, aid: &str, error: Option<&str>) {
    db.execute(
        "INSERT INTO slice_attempts VALUES(?,?,?,?,?,?,?,'dir',?,?)",
        params![
            B,
            slice,
            P,
            aid,
            "a".repeat(40),
            format!("sakti/w/{M}/{aid}"),
            format!("/{SECRET}/{aid}"),
            if error.is_some() {
                "needs_attention"
            } else {
                "prepared"
            },
            error
        ],
    )
    .unwrap();
}

pub fn worker(
    db: &Connection,
    bid: &str,
    slice: &str,
    aid: &str,
    state: &str,
    error: Option<&str>,
) {
    let mid = if bid == B { M } else { N };
    db.execute(
        "INSERT INTO lifecycle_worker_attempts VALUES(?,?,?,?,?,?,?,'dir',?,1,'ask_for_approval',?)",
        params![
            aid, bid, slice, P, "a".repeat(40), format!("sakti/w/{mid}/{aid}"),
            format!("/{SECRET}/{aid}"), state, error
        ],
    )
    .unwrap();
    db.execute(
        "INSERT INTO worker_control(attempt_id,selection_json) VALUES(?,?)",
        [aid, SELECTED],
    )
    .unwrap();
}

pub fn bind(db: &Connection, slice: &str, aid: &str) {
    db.execute(
        "INSERT OR REPLACE INTO lifecycle_current_workers VALUES(?,?,?,?)",
        [B, slice, P, aid],
    )
    .unwrap();
}

pub fn legacy(db: &Connection, aid: &str, op: &str, decision: Option<&str>) {
    let permission = id();
    db.execute(
        "INSERT INTO worker_permissions VALUES(?,?,?,?,?,NULL)",
        params![permission, aid, op, SECRET, decision],
    )
    .unwrap();
    db.execute(
        "UPDATE worker_control SET permission_id=?,checkpoint=? WHERE attempt_id=?",
        [permission.as_str(), SECRET, aid],
    )
    .unwrap();
}

pub struct Fixture {
    pub root: PathBuf,
    pub db: Connection,
    pub app: Router,
}

impl Fixture {
    pub fn v12() -> Self {
        let root = std::env::temp_dir().join(format!("sakti-chat-{}", id()));
        fs::create_dir(&root).unwrap();
        let db = Connection::open(root.join("host.sqlite3")).unwrap();
        seed(&db);
        graph(&db, M, B);
        let app = crate::worker_chat::router(root.clone());
        Self { root, db, app }
    }

    pub fn new() -> Self {
        let f = Self::v12();
        f.migrate();
        f
    }

    pub fn migrate(&self) {
        assert_eq!(self.count("PRAGMA user_version"), 12);
        self.batch("BEGIN IMMEDIATE");
        self.batch(crate::worker_chat::SCHEMA);
        self.batch("PRAGMA user_version=13; COMMIT");
    }

    pub fn prepared() -> Self {
        let f = Self::new();
        reserve(&f.db, "api", A, None);
        worker(&f.db, B, "api", A, "prepared", None);
        bind(&f.db, "api", A);
        f
    }

    pub fn retry(&self) {
        self.db
            .execute("DELETE FROM slice_attempts WHERE attempt_id=?", [A])
            .unwrap();
        reserve(&self.db, "api", OTHER, None);
        worker(&self.db, B, "api", OTHER, "prepared", None);
        bind(&self.db, "api", OTHER);
        self.db
            .execute(
                "UPDATE lifecycle_worker_attempts SET state='failed' WHERE attempt_id=?",
                [A],
            )
            .unwrap();
    }

    pub fn run(&self, generation: u32, text: &str, active: bool) -> String {
        let op = id();
        self.db
            .execute(
                "INSERT INTO worker_runs VALUES(?,?,?,'dispatched',?,NULL,NULL,?)",
                params![op, A, generation, !active, text],
            )
            .unwrap();
        self.db
            .execute(
                "UPDATE lifecycle_worker_attempts SET version=?,state=? WHERE attempt_id=?",
                params![
                    if active { generation } else { generation + 1 },
                    if active { "running" } else { "prepared" },
                    A
                ],
            )
            .unwrap();
        self.db
            .execute(
                "UPDATE worker_control SET safe=? WHERE attempt_id=?",
                params![!active, A],
            )
            .unwrap();
        op
    }

    pub fn original(&self) {
        self.run(2, "The previous check failed.", false);
    }

    pub fn claim(&self, op: &str, status: &str) {
        self.db
            .execute(
                "UPDATE worker_chat_messages SET status=?,operation_id=? WHERE request_id=?",
                [status, op, R],
            )
            .unwrap();
    }

    pub fn batch(&self, sql: &str) {
        self.db.execute_batch(sql).unwrap();
    }

    pub fn count(&self, sql: &str) -> i64 {
        self.db.query_row(sql, [], |r| r.get(0)).unwrap()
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
                let operation: String = self
                    .db
                    .query_row(
                        "SELECT operation_id FROM worker_runs WHERE attempt_id=? AND generation=?",
                        rusqlite::params![attempt, reply["generation"].as_u64().unwrap()],
                        |r| r.get(0),
                    )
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
