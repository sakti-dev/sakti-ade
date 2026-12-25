use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
};

use reylo::sqlx::{self, Connection as _, SqliteConnection, sqlite::SqliteConnectOptions};
use sakti_runtime_contract::{RunCompletion, RunEvent, RunPort, RunPurpose};
use serde_json::{Value, json};
use tokio::{io::AsyncWriteExt, sync::watch};
use uuid::Uuid;

use crate::mission_verify::{self as verify, Ports, Service};

pub const M: &str = "2c139491-cf7e-495f-8000-000000000001";
pub const B: &str = "2c139491-cf7e-495f-8000-000000000002";
pub const P: &str = "2c139491-cf7e-495f-8000-000000000004";
pub const Q: &str = "2c139491-cf7e-495f-8000-000000000005";

pub fn cases() -> Value {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/missions/contract/fixtures/cases.json"
    )))
    .unwrap()
}

pub fn id() -> String {
    Uuid::new_v4().to_string()
}

pub fn git(path: &Path, args: &[&str]) -> String {
    let result = Command::new("git")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "user.name=fixture",
            "-c",
            "user.email=test@localhost",
        ])
        .current_dir(path)
        .args(args)
        .output()
        .unwrap();
    assert!(result.status.success(), "{args:?}: {:?}", result.stderr);
    String::from_utf8(result.stdout).unwrap().trim().into()
}

fn stamp(path: &Path) -> String {
    let m = path.metadata().unwrap();
    format!("{}:{}", m.dev(), m.ino())
}

pub async fn connect_db(path: &Path) -> SqliteConnection {
    SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .foreign_keys(true),
    )
    .await
    .unwrap()
}

fn on_sqlx_thread<T: Send + 'static>(
    fut: impl std::future::Future<Output = T> + Send + 'static,
) -> T {
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(fut)
    })
    .join()
    .unwrap()
}

struct Integrated {
    pid: String,
    slice: String,
    attempt: String,
    base: String,
    tip: String,
}

async fn insert_integration(db: &mut SqliteConnection, row: Integrated) {
    sqlx::query(
        "INSERT INTO lifecycle_worker_attempts VALUES(?,?,?,?,?,?,?,?,'completed',1,'full_access',NULL)",
    )
    .bind(&row.attempt)
    .bind(B)
    .bind(&row.slice)
    .bind(&row.pid)
    .bind(&row.base)
    .bind(format!("w/{}", row.attempt))
    .bind(format!("workers/{}", row.attempt))
    .bind("1:2")
    .execute(&mut *db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO lifecycle_current_workers VALUES(?,?,?,?)")
        .bind(B)
        .bind(&row.slice)
        .bind(&row.pid)
        .bind(&row.attempt)
        .execute(&mut *db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO lifecycle_completed_attempts VALUES(?,?)")
        .bind(&row.attempt)
        .bind(&row.tip)
        .execute(&mut *db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO lifecycle_integrations VALUES(?,?,?,?,?,?)")
        .bind(B)
        .bind(&row.slice)
        .bind(&row.pid)
        .bind(&row.attempt)
        .bind(&row.base)
        .bind(&row.tip)
        .execute(&mut *db)
        .await
        .unwrap();
}

pub struct Fixture {
    base: PathBuf,
    pub root: PathBuf,
}

impl Fixture {
    pub fn new() -> Self {
        Self::with_base(|_, _| {})
    }

    pub fn with_base(stage: impl Fn(&str, &Path)) -> Self {
        Self::with_projects(true, stage)
    }

    pub fn with_projects(two_projects: bool, stage: impl Fn(&str, &Path)) -> Self {
        let base = std::env::temp_dir().canonicalize().unwrap().join(id());
        let root = base.join("host");
        let f = Self { base, root };
        fs::create_dir_all(f.tree(P).parent().unwrap()).unwrap();
        let host = Path::new(env!("CARGO_MANIFEST_DIR"));
        let paths: Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/mission-service-schema-paths.json"
        )))
        .unwrap();
        let schemas: Vec<String> = paths["verify"]
            .as_array()
            .unwrap()
            .iter()
            .map(|path| fs::read_to_string(host.join(path.as_str().unwrap())).unwrap())
            .collect();
        assert_eq!(cases()["build"]["mission_id"], M);
        let leader = json!({"configuration":{"agent_id":"vibe","model":null,"options":{}},"profile_id":null});
        let content = json!({"markdown":"acceptance criteria","projects":[]});
        let spec = json!({"mission_id":M,"revision":1,"origin":"user","source_turn_id":null,"content":content});
        let projects = if two_projects {
            &[(P, "api"), (Q, "app")][..]
        } else {
            &[(P, "api")][..]
        };
        let mut slices = vec![
            json!({"id":"api","project_id":P,"title":"API","objective":"List","depends_on":[]}),
        ];
        if two_projects {
            slices.push(json!({"id":"app","project_id":Q,"title":"Client","objective":"Read","depends_on":["api"]}));
        }
        let graph = json!({"slices":slices});
        let mut project_rows = Vec::new();
        for (i, &(pid, slice)) in projects.iter().enumerate() {
            let root = f.repo(pid);
            fs::create_dir(&root).unwrap();
            git(&root, &["init", "-qb", "main"]);
            fs::write(root.join("tracked"), "base\n").unwrap();
            git(&root, &["add", "."]);
            stage(pid, &root);
            git(&root, &["commit", "-qm", "base"]);
            let base = git(&root, &["rev-parse", "HEAD"]);
            let tree = f.tree(pid);
            let branch = format!("sakti/m/{M}/{pid}");
            git(
                &root,
                &[
                    "worktree",
                    "add",
                    "-qb",
                    &branch,
                    tree.to_str().unwrap(),
                    &base,
                ],
            );
            let common = root.join(".git");
            let location = json!({"root":root,"common":common,"root_id":stamp(&root),"common_id":stamp(&common)});
            let project = json!({"project_id":pid,"name":slice,"base_branch":"refs/heads/main","base_commit":base});
            let integrated = f.prepare_integration(pid, slice);
            project_rows.push((
                i64::try_from(i).unwrap(),
                pid.to_owned(),
                project.to_string(),
                base,
                branch,
                location.to_string(),
                stamp(&tree),
                tree.to_str().unwrap().to_owned(),
                integrated,
            ));
        }
        let db_path = f.root.join("host.sqlite3");
        let leader_json = leader.to_string();
        let content_json = content.to_string();
        let spec_json = spec.to_string();
        let graph_json = graph.to_string();
        let gen_id = id();
        on_sqlx_thread(async move {
            let mut db = connect_db(&db_path).await;
            sqlx::raw_sql("PRAGMA journal_mode=WAL;")
                .execute(&mut db)
                .await
                .unwrap();
            for sql in schemas {
                sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
                    .execute(&mut db)
                    .await
                    .unwrap();
            }
            for sql in [verify::SCHEMA, verify::CHECK_SCHEMA, verify::CHAT_SCHEMA] {
                sqlx::raw_sql(sql).execute(&mut db).await.unwrap();
            }
            sqlx::raw_sql(
                "INSERT INTO mission_proposals VALUES(1,'p','o',1);
                 INSERT INTO mission_revisions VALUES('p',1,'{}','{}');",
            )
            .execute(&mut db)
            .await
            .unwrap();
            sqlx::query("INSERT INTO mission_approvals VALUES(1,?,'p',1,'chat','{}',?)")
                .bind(M)
                .bind(&leader_json)
                .execute(&mut db)
                .await
                .unwrap();
            sqlx::query("INSERT INTO mission_delivery_gate VALUES(?,1,1,?)")
                .bind(M)
                .bind(B)
                .execute(&mut db)
                .await
                .unwrap();
            sqlx::query("INSERT INTO specify_revisions VALUES(?,1,'user',NULL,?)")
                .bind(M)
                .bind(&content_json)
                .execute(&mut db)
                .await
                .unwrap();
            sqlx::query("INSERT INTO specify_approvals VALUES(?,1)")
                .bind(M)
                .execute(&mut db)
                .await
                .unwrap();
            sqlx::query("INSERT INTO build_authorizations(build_id,mission_id,revision,specification,state,error) VALUES(?,?,1,?,'ready',NULL)")
                .bind(B)
                .bind(M)
                .bind(&spec_json)
                .execute(&mut db)
                .await
                .unwrap();
            sqlx::query("INSERT INTO slice_generations VALUES(?,?,'ready',NULL,?)")
                .bind(B)
                .bind(&gen_id)
                .bind(&graph_json)
                .execute(&mut db)
                .await
                .unwrap();
            sqlx::query("INSERT INTO lifecycle_state VALUES(?,'build',1,1,NULL,0,NULL)")
                .bind(B)
                .execute(&mut db)
                .await
                .unwrap();
            for (
                ordinal,
                pid,
                project,
                base,
                branch,
                location,
                tree_stamp,
                tree_path,
                integrated,
            ) in project_rows
            {
                sqlx::query("INSERT INTO mission_members VALUES(?,?,?,?)")
                    .bind(M)
                    .bind(ordinal)
                    .bind(&pid)
                    .bind(&project)
                    .execute(&mut db)
                    .await
                    .unwrap();
                sqlx::query(
                    "INSERT INTO build_members VALUES(?,?,'refs/heads/main',?,?,?,?,?,'ready',NULL)",
                )
                .bind(B)
                .bind(&pid)
                .bind(&base)
                .bind(&branch)
                .bind(&location)
                .bind(&tree_stamp)
                .bind(&tree_path)
                .execute(&mut db)
                .await
                .unwrap();
                insert_integration(&mut db, integrated).await;
            }
            db.close().await.unwrap();
        });
        f
    }

    fn prepare_integration(&self, pid: &str, slice: &str) -> Integrated {
        let tree = self.tree(pid);
        let base = git(&tree, &["rev-parse", "HEAD"]);
        fs::write(tree.join("tracked"), format!("integrated {slice}\n")).unwrap();
        git(&tree, &["commit", "-qam", slice]);
        let tip = git(&tree, &["rev-parse", "HEAD"]);
        let attempt = if slice == "api" {
            cases()["completed"]["key"]["attempt_id"]
                .as_str()
                .unwrap()
                .to_owned()
        } else {
            id()
        };
        Integrated {
            pid: pid.to_owned(),
            slice: slice.to_owned(),
            attempt,
            base,
            tip,
        }
    }

    pub fn integrate(&self, pid: &str, slice: &str) {
        let row = self.prepare_integration(pid, slice);
        let db_path = self.root.join("host.sqlite3");
        on_sqlx_thread(async move {
            let mut db = connect_db(&db_path).await;
            insert_integration(&mut db, row).await;
            db.close().await.unwrap();
        });
    }

    pub async fn db(&self) -> SqliteConnection {
        connect_db(&self.root.join("host.sqlite3")).await
    }

    pub fn sql(&self, sql: &str) {
        let db_path = self.root.join("host.sqlite3");
        let sql = sql.to_owned();
        on_sqlx_thread(async move {
            let mut db = connect_db(&db_path).await;
            sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
                .execute(&mut db)
                .await
                .unwrap();
            db.close().await.unwrap();
        });
    }

    pub fn get(&self, sql: &str) -> String {
        let db_path = self.root.join("host.sqlite3");
        let sql = sql.to_owned();
        on_sqlx_thread(async move {
            let mut db = connect_db(&db_path).await;
            let value = sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(sql))
                .fetch_one(&mut db)
                .await
                .unwrap();
            db.close().await.unwrap();
            value
        })
    }

    pub fn phase(&self) -> String {
        self.get("SELECT phase FROM lifecycle_state")
    }

    pub fn tree(&self, pid: &str) -> PathBuf {
        self.root
            .join("missions")
            .join(M)
            .join("worktrees")
            .join(pid)
    }

    pub fn repo(&self, pid: &str) -> PathBuf {
        self.base.join(pid)
    }

    pub async fn open(&self, ports: Ports) -> Service {
        verify::open(self.root.clone(), ports).await.unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

pub fn scripted(review: Value, graph: Value) -> Ports {
    Ports {
        codemode: None,
        snapshot: None,
        verdict: None,
        repair_tools: false,
        review: Arc::new(move |_, tx, _| {
            let v = review.clone();
            Box::pin(async move {
                tx.send(RunEvent::TextDelta(v.to_string())).await.unwrap();
                Ok(serde_json::from_value(v).unwrap())
            })
        }),
        rework: Arc::new(move |req, tx, _| {
            let v = graph.clone();
            assert_eq!(req.leader.configuration.agent_id, "vibe");
            assert!(!req.accepted.is_empty());
            Box::pin(async move {
                tx.send(RunEvent::TextDelta(v.to_string())).await.unwrap();
                serde_json::from_value(v)
                    .map(super::super::review::RepairDecision::Graph)
                    .map_err(|_| sakti_runtime_contract::RunFailure {
                        code: sakti_runtime_contract::RunErrorCode::Protocol,
                        dispatch: sakti_runtime_contract::DispatchState::Dispatched,
                    })
            })
        }),
    }
}

pub fn pass() -> Ports {
    scripted(cases()["pass"].clone(), cases()["rework"].clone())
}

/// A rework turn that returns one typed decision, streaming the same outcome as
/// text so the structured-only validation path is exercised too.
pub fn decided(review: Value, decision: super::super::review::RepairDecision) -> Ports {
    use super::super::review::RepairDecision;
    Ports {
        codemode: None,
        snapshot: None,
        verdict: None,
        repair_tools: false,
        review: Arc::new(move |_, tx, _| {
            let v = review.clone();
            Box::pin(async move {
                tx.send(RunEvent::TextDelta(v.to_string())).await.unwrap();
                Ok(serde_json::from_value(v).unwrap())
            })
        }),
        rework: Arc::new(move |req, tx, _| {
            let decision = decision.clone();
            assert_eq!(req.leader.configuration.agent_id, "vibe");
            assert!(!req.accepted.is_empty());
            Box::pin(async move {
                let text = match &decision {
                    RepairDecision::Graph(slices) => {
                        serde_json::to_value(slices).unwrap().to_string()
                    }
                    RepairDecision::Evidence { summary } => summary.clone(),
                    RepairDecision::ScopeHold => {
                        serde_json::json!({"hold":"scope_change_required"}).to_string()
                    }
                };
                tx.send(RunEvent::TextDelta(text)).await.unwrap();
                Ok(decision)
            })
        }),
    }
}

pub async fn tick(service: &Service) {
    let (_tx, stop) = watch::channel(false);
    service.tick(M, &stop).await.unwrap();
}

pub fn peer() -> RunPort {
    Arc::new(|req, tx, _| {
        Box::pin(async move {
            assert_eq!(req.purpose, RunPurpose::Verify);
            assert!(req.history.is_empty());
            assert_eq!(req.cwd.parent(), Some(req.data_dir.as_path()));
            let mut child = tokio::process::Command::new("python3")
                .args(["-I", "-c", include_str!("reviewer.py")])
                .current_dir(&req.cwd)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .unwrap();
            let mut stdin = child.stdin.take().unwrap();
            for frame in [
                json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientCapabilities":{}}}),
                json!({"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":req.cwd,"mcpServers":[]}}),
                json!({"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{"sessionId":"isolated","prompt":[{"type":"text","text":req.instructions}]}}),
            ] {
                stdin
                    .write_all(format!("{frame}\n").as_bytes())
                    .await
                    .unwrap();
            }
            drop(stdin);
            let output = child.wait_with_output().await.unwrap();
            assert!(output.status.success());
            let mut ended = false;
            for line in String::from_utf8(output.stdout).unwrap().lines() {
                let frame: Value = serde_json::from_str(line).unwrap();
                if frame["method"] == "session/update" {
                    let delta = frame["params"]["update"]["content"]["text"]
                        .as_str()
                        .unwrap();
                    tx.send(RunEvent::TextDelta(delta.to_owned()))
                        .await
                        .unwrap();
                }
                ended |= frame["result"]["stopReason"] == "end_turn";
            }
            assert!(ended);
            Ok(RunCompletion {
                provider_session_id: None,
            })
        })
    })
}
