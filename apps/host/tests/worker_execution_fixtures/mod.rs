//! Real repository, Build and delivery gate, shared lifecycle schema, loopback router.
use crate::{
    builds,
    lifecycle_contract::IntegrationReceipt,
    mission_diff_fixtures::{BUILD, Fixture, MISSION, PROJECT, git},
    work_slices::{
        Scheduler, claims,
        store::{Attempt, Store},
    },
    worker_execution::{self, Service, WorkerPort},
};
use reylo::sqlx::{
    self, ConnectOptions as _, SqliteConnection, SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    ops::Deref,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::watch,
    task::JoinHandle,
    time::{sleep, timeout},
};
use uuid::Uuid;

pub const PERMISSION: &str = "22222222-2222-4222-8222-222222222222";
pub fn id() -> String {
    Uuid::new_v4().to_string()
}

pub struct Case(Fixture);
impl Deref for Case {
    type Target = Fixture;
    fn deref(&self) -> &Fixture {
        &self.0
    }
}

impl Case {
    pub async fn new(names: &[&str]) -> Self {
        Self::assigned(names, &[], false).await
    }

    pub async fn for_bridge(names: &[&str]) -> Self {
        // Keep the fixture's socket path within the Unix sockaddr_un limit.
        Self::assigned(names, &[], true).await
    }

    pub async fn conn(&self) -> SqliteConnection {
        SqliteConnectOptions::new()
            .filename(self.data.join("host.sqlite3"))
            .create_if_missing(true)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(5))
            .connect()
            .await
            .unwrap()
    }

    pub async fn db(&self) -> SqlitePool {
        SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(self.data.join("host.sqlite3"))
                    .create_if_missing(true)
                    .foreign_keys(true)
                    .busy_timeout(Duration::from_secs(5)),
            )
            .await
            .unwrap()
    }

    pub async fn assigned(names: &[&str], workers: &[(&str, Value)], short: bool) -> Self {
        Self::setup(names, workers, short, false).await
    }

    #[allow(dead_code, reason = "Used by tests of the current Worker schema")]
    pub async fn migrated(names: &[&str], workers: &[(&str, Value)]) -> Self {
        Self::setup(names, workers, false, true).await
    }

    async fn setup(names: &[&str], workers: &[(&str, Value)], short: bool, migrated: bool) -> Self {
        let parent = if short {
            PathBuf::from("/tmp")
        } else {
            std::env::temp_dir()
        };
        let f = Self(if migrated {
            Fixture::migrated_in(&parent)
        } else {
            Fixture::new_in(&parent)
        });
        let db = f.db().await;
        if !migrated {
            sqlx::raw_sql("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")
                .execute(&db)
                .await
                .unwrap();
            for schema in [
                include_str!("../fixtures/schema/specify.sql"),
                include_str!("../fixtures/schema/work-slices.sql"),
            ] {
                sqlx::raw_sql(schema).execute(&db).await.unwrap();
            }
        }
        sqlx::query("INSERT INTO projects VALUES(?,'test',?,?)")
            .bind(PROJECT)
            .bind(f.project.to_str())
            .bind(f.project.join(".git").to_str())
            .execute(&db)
            .await
            .unwrap();
        let member = json!({"project_id":PROJECT,"name":"test","base_branch":"refs/heads/main",
                            "base_commit":f.base});
        sqlx::query("UPDATE mission_members SET project_json=?")
            .bind(member.to_string())
            .execute(&db)
            .await
            .unwrap();
        let selection = json!({"configuration":{"agent_id":"mistral-vibe","model":"large","options":{}},
                               "profile_id":null});
        sqlx::query("UPDATE mission_approvals SET selection_json=?")
            .bind(selection.to_string())
            .execute(&db)
            .await
            .unwrap();
        let content = json!({"markdown":"implement tests","projects":[]});
        let revision = json!({"mission_id":MISSION,"revision":1,"origin":"user","source_turn_id":null,
                              "content":content});
        sqlx::query("UPDATE build_authorizations SET specification=?")
            .bind(revision.to_string())
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO specify_revisions VALUES(?,1,'user',NULL,?)")
            .bind(MISSION)
            .bind(content.to_string())
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO specify_approvals VALUES(?,1)")
            .bind(MISSION)
            .execute(&db)
            .await
            .unwrap();
        let mut graph = names
            .iter()
            .map(|name| {
                json!({"id":name,"title":"test","objective":"test",
            "project_id":PROJECT,"depends_on":[]})
            })
            .collect::<Vec<_>>();
        graph.push(json!({"id":"join","title":"finish","objective":"finish",
                          "project_id":PROJECT,"depends_on":names}));
        for (name, config) in workers {
            let declaration = graph.iter_mut().find(|s| s["id"] == *name).unwrap();
            declaration["worker"] = config.clone();
        }
        sqlx::query("INSERT INTO slice_generations VALUES(?,?,'ready',NULL,?)")
            .bind(BUILD)
            .bind(id())
            .bind(json!({"slices":graph}).to_string())
            .execute(&db)
            .await
            .unwrap();
        db.close().await;
        f
    }

    // Seed genuine v8 reservations before installing migration 10.
    pub async fn reserve(&self, name: &str) -> String {
        let id = id();
        let path = self.path(&id);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let branch = format!("sakti/w/{MISSION}/{id}");
        git(
            &self.project,
            &[
                "worktree",
                "add",
                "-qb",
                &branch,
                path.to_str().unwrap(),
                &self.base,
            ],
        );
        let db = self.db().await;
        sqlx::query("INSERT INTO slice_attempts VALUES(?,?,?,?,?,?,?,?,'prepared',NULL)")
            .bind(BUILD)
            .bind(name)
            .bind(PROJECT)
            .bind(&id)
            .bind(&self.base)
            .bind(&branch)
            .bind(path.to_str())
            .bind(builds::git::stamp(&path).unwrap())
            .execute(&db)
            .await
            .unwrap();
        id
    }
    // Additional Mission, same registered Project, independent branch and slice namespace.
    pub async fn second_mission(&self) -> String {
        let (mid, bid, aid) = (id(), id(), id());
        let tree = self
            .data
            .join("missions")
            .join(&mid)
            .join("worktrees")
            .join(PROJECT);
        let worker = self
            .data
            .join("missions")
            .join(&mid)
            .join("workers")
            .join(&aid);
        let branch = format!("sakti/m/{mid}/{PROJECT}");
        let wbranch = format!("sakti/w/{mid}/{aid}");
        for (path, name) in [(&tree, &branch), (&worker, &wbranch)] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            git(
                &self.project,
                &[
                    "worktree",
                    "add",
                    "-qb",
                    name,
                    path.to_str().unwrap(),
                    &self.base,
                ],
            );
        }
        let db = self.db().await;
        sqlx::raw_sql(
            "PRAGMA foreign_keys=ON;
            INSERT INTO mission_proposals VALUES(2,'second','second-origin',1);
            INSERT INTO mission_revisions VALUES('second',1,'{}','{}');",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO mission_approvals SELECT 2,?,'second',1,'chat2','{}',selection_json
                    FROM mission_approvals WHERE mission_id=?",
        )
        .bind(&mid)
        .bind(MISSION)
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO mission_members SELECT ?,0,project_id,project_json
                    FROM mission_members WHERE mission_id=?",
        )
        .bind(&mid)
        .bind(MISSION)
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO mission_delivery_gate VALUES(?,1,1,?)")
            .bind(&mid)
            .bind(&bid)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO specify_revisions SELECT ?,1,'user',NULL,content
                    FROM specify_revisions WHERE mission_id=?",
        )
        .bind(&mid)
        .bind(MISSION)
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO specify_approvals VALUES(?,1)")
            .bind(&mid)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO build_authorizations SELECT ?,?,1,
                    json_set(specification,'$.mission_id',?),'ready',NULL
                    FROM build_authorizations WHERE build_id=?",
        )
        .bind(&bid)
        .bind(&mid)
        .bind(&mid)
        .bind(BUILD)
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO build_members SELECT ?,project_id,base_branch,base_commit,?,location,
                    ?,?,'ready',NULL FROM build_members WHERE build_id=?",
        )
        .bind(&bid)
        .bind(&branch)
        .bind(builds::git::stamp(&tree).unwrap())
        .bind(tree.to_str())
        .bind(BUILD)
        .execute(&db)
        .await
        .unwrap();
        let graph = json!({"slices":[{"id":"api","title":"Worker","objective":"check",
                                      "project_id":PROJECT,"depends_on":[]}]});
        sqlx::query("INSERT INTO slice_generations VALUES(?,?,'ready',NULL,?)")
            .bind(&bid)
            .bind(id())
            .bind(graph.to_string())
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO slice_attempts VALUES(?,'api',?,?,?,?,?,?,'prepared',NULL)")
            .bind(&bid)
            .bind(PROJECT)
            .bind(&aid)
            .bind(&self.base)
            .bind(&wbranch)
            .bind(worker.to_str())
            .bind(builds::git::stamp(&worker).unwrap())
            .execute(&db)
            .await
            .unwrap();
        aid
    }
    pub fn path(&self, id: &str) -> PathBuf {
        self.data
            .join("missions")
            .join(MISSION)
            .join("workers")
            .join(id)
    }
    pub async fn service(&self, port: WorkerPort) -> Service {
        let mut conn = self.conn().await;
        if !crate::work_slices::store::installed_sqlx(&mut conn)
            .await
            .unwrap()
        {
            sqlx::raw_sql(include_str!("../fixtures/schema/lifecycle.sql"))
                .execute(&mut conn)
                .await
                .unwrap();
            sqlx::raw_sql(worker_execution::SCHEMA)
                .execute(&mut conn)
                .await
                .unwrap();
        }
        worker_execution::open(self.data.clone(), port).unwrap()
    }
    pub async fn count(&self, table: &str) -> i64 {
        let db = self.db().await;
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
            .fetch_one(&db)
            .await
            .unwrap()
    }
    pub async fn release_gate(&self) {
        let db = self.db().await;
        sqlx::query("UPDATE lifecycle_state SET version=version+1,resume_required=0")
            .execute(&db)
            .await
            .unwrap();
    }
    pub async fn can_claim(&self) -> bool {
        let mut conn = self.conn().await;
        claims::candidate_sqlx(&mut conn, &BTreeSet::new())
            .await
            .unwrap()
            .is_some()
    }
    pub async fn claim(&self) -> Attempt {
        let root = self.project.clone();
        let scheduler = Scheduler {
            warm_indexes: Arc::default(),
            store: Store(Arc::new(self.data.clone())),
            ports: builds::Ports {
                mission: Arc::new(|_| unreachable!()),
                approved_spec: Arc::new(|_, _| unreachable!()),
                project_location: Arc::new(move |_| {
                    let path = root.clone();
                    Box::pin(async move { Ok(path) })
                }),
            },
        };
        let skip = BTreeSet::new();
        let mut conn = self.conn().await;
        let target = claims::candidate_sqlx(&mut conn, &skip)
            .await
            .unwrap()
            .unwrap();
        let (_tx, stop) = watch::channel(false);
        let pin = scheduler.pin(&target, &stop).await.unwrap();
        let job = claims::claim_sqlx(&mut conn, &self.data, &target, &skip, &pin)
            .await
            .unwrap()
            .unwrap();
        let result = job.attempt.clone();
        scheduler.prepare(job, &stop).await.unwrap();
        result
    }
    pub async fn wait(&self, id: &str, expected: &str) {
        let db = self.db().await;
        timeout(Duration::from_secs(15), async {
            loop {
                let state: Option<String> = sqlx::query_scalar(
                    "SELECT state FROM lifecycle_worker_attempts WHERE attempt_id=?",
                )
                .bind(id)
                .fetch_optional(&db)
                .await
                .unwrap();
                if state.as_deref() == Some(expected) {
                    break;
                }
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
    }

    pub async fn receipt(&self, slice: &str) -> String {
        let cases: Value = serde_json::from_str(include_str!(
            "../../src/missions/contract/fixtures/cases.json"
        ))
        .unwrap();
        let mut receipt: IntegrationReceipt =
            serde_json::from_value(cases["integrated"].clone()).unwrap();
        let db = self.db().await;
        let (attempt, oid): (String, String) = sqlx::query_as(
            "SELECT attempt_id,result_commit FROM lifecycle_current_workers
             JOIN lifecycle_completed_attempts USING(attempt_id) WHERE build_id=? AND slice_id=?",
        )
        .bind(BUILD)
        .bind(slice)
        .fetch_one(&db)
        .await
        .unwrap();
        receipt.key.build_id = BUILD.into();
        receipt.key.project_id = PROJECT.into();
        receipt.key.attempt_id = attempt;
        receipt.key.slice_id = slice.into();
        receipt.previous_mission_commit = git(&self.tree, &["rev-parse", "HEAD"]);
        // Adjacent integration fixture advances only this disposable Mission checkout.
        git(&self.tree, &["merge", "--ff-only", &oid]);
        receipt.mission_commit = git(&self.tree, &["rev-parse", "HEAD"]);
        let k = receipt.key;
        sqlx::query("INSERT INTO lifecycle_integrations VALUES(?,?,?,?,?,?)")
            .bind(&k.build_id)
            .bind(&k.slice_id)
            .bind(&k.project_id)
            .bind(&k.attempt_id)
            .bind(&receipt.previous_mission_commit)
            .bind(&receipt.mission_commit)
            .execute(&db)
            .await
            .unwrap();
        receipt.mission_commit
    }

    pub fn peer(&self, mode: &str) -> PathBuf {
        let base = self.data.join("harnesses/mistral-vibe");
        let op = id();
        let bin = base.join("versions").join(&op).join(".venv/bin");
        fs::create_dir_all(&bin).unwrap();
        let path = bin.join("vibe-acp");
        let peer = include_bytes!("peer.py");
        fs::write(&path, peer).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(bin.join("mode"), mode).unwrap();
        let active = json!({"op":op,"relative":".venv/bin/vibe-acp","version":"3.2.1",
            "integrity":"fixture","sha256":format!("{:x}",Sha256::digest(peer)),"npm_tree":null});
        fs::write(base.join("active.json"), active.to_string()).unwrap();
        bin
    }

    pub async fn http(&self, service: &Service) -> Http {
        let router = worker_execution::router(service.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!(
            "http://{}/v1/missions/{MISSION}/workers",
            listener.local_addr().unwrap()
        );
        let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Http {
            origin,
            task,
            client: reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(5))
                .build()
                .unwrap(),
        }
    }
}

pub struct Http {
    origin: String,
    task: JoinHandle<()>,
    client: reqwest::Client,
}
impl Drop for Http {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Http {
    pub async fn post(&self, route: &str, body: Value) -> u16 {
        let r = self
            .client
            .post(format!("{}/{route}", self.origin))
            .header("content-type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(r.headers()["cache-control"], "no-store");
        r.status().as_u16()
    }
    pub async fn cmd(&self, attempt: &str, action: &str) -> u16 {
        self.post(&format!("{attempt}/{action}"), json!({"request_id":id()}))
            .await
    }
    pub async fn get(&self) -> Value {
        let r = self.client.get(&self.origin).send().await.unwrap();
        assert_eq!(r.status().as_u16(), 200);
        assert_eq!(r.headers()["cache-control"], "no-store");
        serde_json::from_str(&r.text().await.unwrap()).unwrap()
    }
    pub async fn mode(&self, mode: &str) {
        let r = self
            .client
            .put(format!("{}/permission-mode", self.origin))
            .header("content-type", "application/json")
            .body(json!({"request_id":id(),"permission_mode":mode}).to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), 202);
    }
}

type Pump = (watch::Sender<bool>, JoinHandle<Result<(), String>>);
pub fn start(s: &Service) -> Pump {
    let service = s.clone();
    let (tx, rx) = watch::channel(false);
    (
        tx,
        tokio::spawn(async move { service.run_pending(rx).await }),
    )
}
pub async fn stop(pump: Pump) {
    pump.0.send_replace(true);
    timeout(Duration::from_secs(10), pump.1)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}
pub async fn wait(mut condition: impl FnMut() -> bool) {
    timeout(Duration::from_secs(15), async {
        while !condition() {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
}
pub async fn wait_async<F, Fut>(mut condition: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    timeout(Duration::from_secs(15), async {
        while !condition().await {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
}
