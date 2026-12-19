use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
};

use rusqlite::{Connection, params};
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
        let db = f.db();
        db.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
        let host = Path::new(env!("CARGO_MANIFEST_DIR"));
        let paths: Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/mission-service-schema-paths.json"
        )))
        .unwrap();
        for path in paths["verify"].as_array().unwrap() {
            let sql = fs::read_to_string(host.join(path.as_str().unwrap())).unwrap();
            db.execute_batch(&sql).unwrap();
        }
        db.execute_batch(verify::SCHEMA).unwrap();
        db.execute_batch(verify::CHECK_SCHEMA).unwrap();
        db.execute_batch(verify::CHAT_SCHEMA).unwrap();
        assert_eq!(cases()["build"]["mission_id"], M);
        db.execute_batch(
            "INSERT INTO mission_proposals VALUES(1,'p','o',1);
             INSERT INTO mission_revisions VALUES('p',1,'{}','{}');",
        )
        .unwrap();
        let leader = json!({"configuration":{"agent_id":"vibe","model":null,"options":{}},"profile_id":null});
        db.execute(
            "INSERT INTO mission_approvals VALUES(1,?,'p',1,'chat','{}',?)",
            params![M, leader.to_string()],
        )
        .unwrap();
        db.execute("INSERT INTO mission_delivery_gate VALUES(?,1,1,?)", [M, B])
            .unwrap();
        let content = json!({"markdown":"acceptance criteria","projects":[]});
        let spec = json!({"mission_id":M,"revision":1,"origin":"user","source_turn_id":null,"content":content});
        db.execute(
            "INSERT INTO specify_revisions VALUES(?,1,'user',NULL,?)",
            params![M, content.to_string()],
        )
        .unwrap();
        db.execute("INSERT INTO specify_approvals VALUES(?,1)", [M])
            .unwrap();
        db.execute(
            "INSERT INTO build_authorizations VALUES(?,?,1,?,'ready',NULL)",
            params![B, M, spec.to_string()],
        )
        .unwrap();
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
        db.execute(
            "INSERT INTO slice_generations VALUES(?,?,'ready',NULL,?)",
            params![B, id(), graph.to_string()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO lifecycle_state VALUES(?,'build',1,1,NULL,0,NULL)",
            [B],
        )
        .unwrap();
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
            db.execute(
                "INSERT INTO mission_members VALUES(?,?,?,?)",
                params![M, i, pid, project.to_string()],
            )
            .unwrap();
            db.execute(
                "INSERT INTO build_members VALUES(?,?,'refs/heads/main',?,?,?,?,?,'ready',NULL)",
                params![
                    B,
                    pid,
                    base,
                    branch,
                    location.to_string(),
                    stamp(&tree),
                    tree.to_str().unwrap()
                ],
            )
            .unwrap();
            f.integrate(pid, slice);
        }
        f
    }

    pub fn integrate(&self, pid: &str, slice: &str) {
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
        let db = self.db();
        db.execute("INSERT INTO lifecycle_worker_attempts VALUES(?,?,?,?,?,?,?,?,'completed',1,'full_access',NULL)",
                   params![attempt,B,slice,pid,base,format!("w/{attempt}"),format!("workers/{attempt}"),"1:2"]).unwrap();
        db.execute(
            "INSERT INTO lifecycle_current_workers VALUES(?,?,?,?)",
            params![B, slice, pid, attempt],
        )
        .unwrap();
        db.execute(
            "INSERT INTO lifecycle_completed_attempts VALUES(?,?)",
            params![attempt, tip],
        )
        .unwrap();
        db.execute(
            "INSERT INTO lifecycle_integrations VALUES(?,?,?,?,?,?)",
            params![B, slice, pid, attempt, base, tip],
        )
        .unwrap();
    }

    pub fn db(&self) -> Connection {
        let db = Connection::open(self.root.join("host.sqlite3")).unwrap();
        db.pragma_update(None, "foreign_keys", true).unwrap();
        db
    }

    pub fn sql(&self, sql: &str) {
        self.db().execute_batch(sql).unwrap();
    }

    pub fn get(&self, sql: &str) -> String {
        self.db().query_row(sql, [], |r| r.get(0)).unwrap()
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

    pub fn open(&self, ports: Ports) -> Service {
        verify::open(self.root.clone(), ports).unwrap()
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
