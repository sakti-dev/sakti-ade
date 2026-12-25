//! Isolated loopback router, real Git and SQLite; no sibling runtime or credentials.
#[allow(
    dead_code,
    reason = "this standalone Build fixture does not wire Mission Leader"
)]
#[path = "../src/missions/build/mod.rs"]
mod builds;
#[allow(dead_code, reason = "Standalone tests mount selected Host modules")]
#[path = "../src/db/shared.rs"]
mod db;
#[allow(dead_code, reason = "Standalone tests mount selected Host modules")]
#[path = "../src/missions/contract/mod.rs"]
mod lifecycle_contract;

use builds::{Builds, Ports};
use reylo::sqlx::{self, SqliteConnection};
use sakti_protocol::{BuildPreparation, BuildPreparationStatus as B, BuildPreview, Mission};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    net::SocketAddr,
    os::unix::fs::{MetadataExt, symlink},
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::watch,
    task::JoinHandle,
};
use uuid::Uuid;

fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "user.name=Build fixture",
            "-c",
            "user.email=build@localhost",
        ])
        .args(args)
        .current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim_end().into()
}
struct Fixture {
    base: PathBuf,
    data: PathBuf,
    roots: BTreeMap<String, PathBuf>,
    mid: String,
    ports: Ports,
}
impl Fixture {
    async fn new() -> Self {
        Self::with_first_repo(|_, _| {}).await
    }

    async fn with_first_repo(setup: impl FnOnce(&Path, &str)) -> Self {
        let base = std::env::temp_dir().join(format!("sakti-build-test-{}", Uuid::new_v4()));
        let data = base.join("data");
        fs::create_dir_all(&data).unwrap();
        let mut mission: Mission = serde_json::from_str(include_str!(
            "../../../tests/fixtures/protocol/mission/mission.json"
        ))
        .unwrap();
        let preview: BuildPreview = serde_json::from_str(include_str!(
            "../../../tests/fixtures/protocol/build/preview.json"
        ))
        .unwrap();
        let mid = mission.mission_id.clone();
        let database = data.join("host.sqlite3");
        fs::File::create_new(&database).unwrap();
        db::migrate::prepare(&database).await.unwrap();
        let mut db = fixture_database(&database).await;
        sqlx::raw_sql(
            "INSERT INTO mission_proposals(proposal_id, origin_id, current_revision)
             VALUES('proposal','origin',1);
             INSERT INTO mission_revisions VALUES('proposal',1,'{}','[]');",
        )
        .execute(&mut db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO mission_approvals (mission_id, proposal_id, revision, conversation_id, brief_json, selection_json)
             VALUES(?1,'proposal',1,?2,?3,?4)",
        )
        .bind(&mid)
        .bind(&mission.conversation_id)
        .bind(serde_json::to_string(&mission.brief).unwrap())
        .bind(serde_json::to_string(&mission.leader_selection).unwrap())
        .execute(&mut db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO mission_delivery_gate VALUES(?,1,1,NULL)")
            .bind(&mid)
            .execute(&mut db)
            .await
            .unwrap();
        let mut roots = BTreeMap::new();
        let mut setup = Some(setup);
        for p in &mut mission.projects {
            let root = base.join(&p.project_id);
            fs::create_dir(&root).unwrap();
            git(&root, &["init", "-q", "-b", "main"]);
            fs::write(root.join("README"), "committed\n").unwrap();
            if let Some(setup) = setup.take() {
                setup(&root, &mid);
            }
            git(&root, &["add", "--all"]);
            git(&root, &["commit", "-qm", "base"]);
            p.base_commit = git(&root, &["rev-parse", "HEAD"]);
            roots.insert(p.project_id.clone(), root);
        }
        let ports = Ports {
            mission: Arc::new(move |key| {
                let m = mission.clone();
                Box::pin(async move {
                    if key == m.mission_id {
                        Ok(m)
                    } else {
                        Err("mission_not_found".into())
                    }
                })
            }),
            approved_spec: Arc::new(move |key, rev| {
                let s = preview.specification.clone();
                Box::pin(async move { Ok((s.mission_id == key && s.revision == rev).then_some(s)) })
            }),
            project_location: {
                let all = roots.clone();
                Arc::new(move |key| {
                    let v = all.get(&key).cloned();
                    Box::pin(async move { v.ok_or_else(|| "project_unavailable".into()) })
                })
            },
        };
        Self {
            base,
            data,
            mid,
            roots,
            ports,
        }
    }
    async fn service(&self) -> Builds {
        builds::open(&self.data, self.ports.clone()).await.unwrap()
    }
    async fn db(&self) -> SqliteConnection {
        fixture_database(&self.data.join("host.sqlite3")).await
    }
    fn tree(&self, p: &str) -> PathBuf {
        self.data
            .join("missions")
            .join(&self.mid)
            .join("worktrees")
            .join(p)
    }
    fn route(&self, suffix: &str) -> String {
        format!("/v1/missions/{}/{}", self.mid, suffix)
    }
    async fn review(&self, h: &Http) -> Value {
        let prev = h
            .req("GET", &self.route("build-preview"), Value::Null, 200)
            .await;
        json!({"request_id":Uuid::new_v4().to_string(),"specification_revision":prev["specification"]["revision"],"projects":prev["projects"]})
    }
}

async fn fixture_database(file: &Path) -> SqliteConnection {
    db::connect_sqlite(file, db::Policy::Preparation)
        .await
        .unwrap()
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}
struct Http {
    addr: SocketAddr,
    server: JoinHandle<()>,
}
impl Drop for Http {
    fn drop(&mut self) {
        self.server.abort();
    }
}
impl Http {
    async fn new(s: Builds) -> Self {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(l, builds::router(s)).await.unwrap() });
        Self { addr, server }
    }
    async fn call(&self, verb: &str, route: &str, body: &Value) -> (u16, Value) {
        let body = if body.is_null() {
            String::new()
        } else {
            body.to_string()
        };
        let msg = format!(
            "{verb} {route} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let mut io = TcpStream::connect(self.addr).await.unwrap();
        io.write_all(msg.as_bytes()).await.unwrap();
        let mut raw = String::new();
        io.read_to_string(&mut raw).await.unwrap();
        let (headers, body) = raw.split_once("\r\n\r\n").unwrap();
        assert!(
            headers.to_lowercase().contains("cache-control: no-store"),
            "{headers}"
        );
        (
            headers.split_whitespace().nth(1).unwrap().parse().unwrap(),
            serde_json::from_str(body).unwrap(),
        )
    }
    async fn req(&self, verb: &str, route: &str, body: Value, status: u16) -> Value {
        let (code, v) = self.call(verb, route, &body).await;
        assert_eq!(code, status, "{verb} {route}: {v}");
        v
    }
}
struct Worker {
    stop: watch::Sender<bool>,
    task: JoinHandle<Result<(), String>>,
}
impl Worker {
    fn start(s: Builds) -> Self {
        let (stop, r) = watch::channel(false);
        let task = tokio::spawn(async move { s.run_pending(r).await });
        Self { stop, task }
    }
    async fn stop(self) {
        self.stop.send(true).unwrap();
        self.task.await.unwrap().unwrap();
    }
}
async fn state(s: &Builds, mid: &str, want: B) -> BuildPreparation {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Some(b) = s.current(mid.to_owned()).await.unwrap()
                && b.status == want
            {
                return b;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("preparation settled")
}

#[tokio::test]
async fn reserved_specify_worktrees_start_build_from_pinned_bases_after_main_advances() {
    let f = Fixture::new().await;
    let s = f.service().await;
    let h = Http::new(s.clone()).await;
    let mission = (f.ports.mission)(f.mid.clone()).await.unwrap();
    let (_keep, stop) = watch::channel(false);
    s.ensure_mission_worktrees(&mission, &stop).await.unwrap();
    for root in f.roots.values() {
        git(
            root,
            &[
                "commit",
                "--allow-empty",
                "-qm",
                "advance main before review",
            ],
        );
    }

    let op = f.review(&h).await;
    for project in &mission.projects {
        let reviewed = op["projects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["project_id"] == project.project_id)
            .unwrap();
        assert_eq!(reviewed["base_commit"], project.base_commit);
    }
    for root in f.roots.values() {
        git(
            root,
            &[
                "commit",
                "--allow-empty",
                "-qm",
                "advance main after review",
            ],
        );
    }

    let route = f.route("build");
    let accepted = h.req("POST", &route, op.clone(), 202).await;
    let worker = Worker::start(s.clone());
    let ready = state(&s, &f.mid, B::Ready).await;
    worker.stop().await;
    for project in &mission.projects {
        let worktree = f.tree(&project.project_id);
        assert_eq!(git(&worktree, &["rev-parse", "HEAD"]), project.base_commit);
    }
    assert_eq!(
        h.req("POST", &route, op, 200).await["build_id"],
        accepted["build_id"]
    );
    assert_eq!(ready.build_id, accepted["build_id"]);
}

#[tokio::test]
async fn review_rejects_stale_scope_deleted_ref_and_rolls_back() {
    let f = Fixture::new().await;
    let service = f.service().await;
    let h = Http::new(service).await;
    let path = f.route("build");
    let op = f.review(&h).await;
    let root = f.roots.values().next().unwrap();
    git(root, &["commit", "--allow-empty", "-qm", "moved"]);
    let mut changed = op.clone();
    changed["projects"][0]["base_commit"] = json!(git(root, &["rev-parse", "HEAD"]));
    let v = h.req("POST", &path, changed, 409).await;
    assert_eq!(v["code"], "base_changed");
    assert_eq!(v["preview"]["projects"], op["projects"]);
    let mut bad = f.review(&h).await;
    bad["projects"].as_array_mut().unwrap().pop();
    h.req("POST", &path, bad, 400).await;
    let mut stale = f.review(&h).await;
    stale["specification_revision"] = json!(7);
    let v = h.req("POST", &path, stale, 409).await;
    assert_eq!(v["code"], "specification_conflict");
    sqlx::query("UPDATE mission_delivery_gate SET approved_revision=NULL")
        .execute(&mut f.db().await)
        .await
        .unwrap();
    h.req("POST", &path, op.clone(), 422).await;
    sqlx::query("UPDATE mission_delivery_gate SET approved_revision=1")
        .execute(&mut f.db().await)
        .await
        .unwrap();
    git(root, &["branch", "-m", "other"]);
    assert_eq!(
        h.req("POST", &path, op, 422).await["code"],
        "base_unavailable"
    );
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM build_members")
        .fetch_one(&mut f.db().await)
        .await
        .unwrap();
    assert_eq!(count, 0);
    assert!(!f.data.join("missions").exists());
}
#[tokio::test]
async fn two_repos_exact_once_dirty_sources_and_private_appendices() {
    let f = Fixture::new().await;
    let s = f.service().await;
    let h = Http::new(s.clone()).await;
    let path = f.route("build");
    let op = f.review(&h).await;
    let (a, b) = tokio::join!(h.call("POST", &path, &op), h.call("POST", &path, &op));
    assert!(matches!((a.0, b.0), (200, 202) | (202, 200)));
    assert_eq!(a.1["build_id"], b.1["build_id"]);
    let mut changed = op.clone();
    changed["projects"][0]["base_commit"] = json!("f".repeat(40));
    assert_eq!(
        h.req("POST", &path, changed, 409).await["code"],
        "request_id_conflict"
    );
    let mut indices = Vec::new();
    for root in f.roots.values() {
        git(root, &["commit", "--allow-empty", "-qm", "advance"]);
        fs::write(root.join("README"), "uncommitted\n").unwrap();
        indices.push(fs::read(root.join(".git/index")).unwrap());
        fs::write(root.join(".git/info/exclude"), b"# retained raw\xff").unwrap();
    }
    let worker = Worker::start(s.clone());
    let b = state(&s, &f.mid, B::Ready).await;
    worker.stop().await;
    for (n, ((pid, root), member)) in f.roots.iter().zip(&b.projects).enumerate() {
        let tree = f.tree(pid);
        assert_eq!(git(&tree, &["rev-parse", "HEAD"]), member.base_commit);
        assert_eq!(git(&tree, &["branch", "--show-current"]), member.branch);
        assert!(!tree.join(".agents/missions").exists());
        assert!(git(&tree, &["status", "--porcelain"]).is_empty());
        assert!(git(&tree, &["ls-files", "--", ".agents"]).is_empty());
        assert_eq!(fs::read(root.join(".git/index")).unwrap(), indices[n]);
        assert_eq!(fs::read(root.join("README")).unwrap(), b"uncommitted\n");
        assert!(fs::read(root.join(".git/info/exclude")).unwrap() == b"# retained raw\xff");
    }
    assert_eq!(h.req("POST", &path, op, 200).await["status"], "ready");
}
#[tokio::test]
async fn restart_reconciles_intent_git_and_path_windows() {
    for point in ["after_intent", "after_git", "after_path"] {
        let f = Fixture::new().await;
        let s = f.service().await;
        *s.inject.lock().unwrap() = Some(point);
        let h = Http::new(s.clone()).await;
        let op = f.review(&h).await;
        let accepted = h.req("POST", &f.route("build"), op, 202).await;
        let w = Worker::start(s.clone());
        state(&s, &f.mid, B::Interrupted).await;
        w.stop().await;
        drop(h);
        drop(s);
        let first = f.tree(f.roots.keys().next().unwrap());
        let stamp = fs::metadata(&first).ok().map(|m| m.ino());
        for root in f.roots.values() {
            git(root, &["commit", "--allow-empty", "-qm", "new upstream"]);
        }
        let s = f.service().await;
        let h = Http::new(s.clone()).await;
        let op = json!({ "request_id": Uuid::new_v4().to_string(), "expected_build_id": accepted["build_id"] });
        h.req("POST", &f.route("build/retry"), op.clone(), 202)
            .await;
        let w = Worker::start(s.clone());
        state(&s, &f.mid, B::Ready).await;
        w.stop().await;
        if let Some(ino) = stamp {
            assert_eq!(fs::metadata(first).unwrap().ino(), ino)
        }
        assert_eq!(
            h.req("POST", &f.route("build/retry"), op, 200).await["status"],
            "ready"
        );
    }
}
#[tokio::test]
async fn retain_foreign_path_and_edited_ready_sibling() {
    let f = Fixture::new().await;
    let s = f.service().await;
    let h = Http::new(s.clone()).await;
    let op = f.review(&h).await;
    let approved = h.req("POST", &f.route("build"), op, 202).await;
    let mut ids = f.roots.keys();
    let ready = f.tree(ids.next().unwrap());
    let foreign = f.tree(ids.next().unwrap());
    fs::create_dir_all(&foreign).unwrap();
    fs::write(foreign.join("mine"), "do not remove").unwrap();
    let w = Worker::start(s.clone());
    let failed = state(&s, &f.mid, B::Failed).await;
    assert_eq!(
        failed.projects[0].status,
        sakti_protocol::WorktreePreparationStatus::Ready
    );
    assert_eq!(
        fs::read_to_string(foreign.join("mine")).unwrap(),
        "do not remove"
    );
    let inode = fs::metadata(&ready).unwrap().ino();
    fs::write(ready.join("README"), "local change").unwrap();
    fs::rename(&foreign, f.base.join("owner-moved")).unwrap();
    let retry = json!({ "request_id": Uuid::new_v4().to_string(), "expected_build_id": approved["build_id"] });
    h.req("POST", &f.route("build/retry"), retry, 202).await;
    let failed = state(&s, &f.mid, B::Failed).await;
    w.stop().await;
    assert_eq!(
        failed.projects[0].status,
        sakti_protocol::WorktreePreparationStatus::NeedsAttention
    );
    assert_eq!(
        failed.projects[1].status,
        sakti_protocol::WorktreePreparationStatus::Ready
    );
    assert_eq!(fs::metadata(&ready).unwrap().ino(), inode);
    assert_eq!(
        fs::read_to_string(ready.join("README")).unwrap(),
        "local change"
    );
}
#[tokio::test]
async fn symlink_parent_never_receives_worktree_and_tracked_agent_files_are_preserved() {
    for alias in [true, false] {
        let f = Fixture::with_first_repo(|root, mission| {
            if !alias {
                let out = root.join(".agents/missions").join(mission);
                fs::create_dir_all(&out).unwrap();
                fs::write(out.join("SPEC.md"), "tracked body").unwrap();
            }
        })
        .await;
        let s = f.service().await;
        let h = Http::new(s.clone()).await;
        if alias {
            symlink(&f.base, f.data.join("missions")).unwrap()
        }
        let op = f.review(&h).await;
        h.req("POST", &f.route("build"), op, 202).await;
        let w = Worker::start(s.clone());
        let expected = if alias { B::Failed } else { B::Ready };
        let build = state(&s, &f.mid, expected).await;
        w.stop().await;
        if alias {
            assert!(!f.base.join(&f.mid).exists())
        } else {
            assert_eq!(
                build.projects[0].status,
                sakti_protocol::WorktreePreparationStatus::Ready
            );
            assert_eq!(
                fs::read_to_string(
                    f.tree(f.roots.keys().next().unwrap())
                        .join(".agents/missions")
                        .join(&f.mid)
                        .join("SPEC.md")
                )
                .unwrap(),
                "tracked body"
            );
        }
    }
}
#[tokio::test]
async fn db_failure_after_gate_update_rolls_back_entire_authorization() {
    let f = Fixture::new().await;
    let s = f.service().await;
    let h = Http::new(s).await;
    sqlx::raw_sql(
        "CREATE TRIGGER reject_insert BEFORE INSERT ON build_members
         BEGIN SELECT RAISE(ABORT,'injected'); END;",
    )
    .execute(&mut f.db().await)
    .await
    .unwrap();
    let op = f.review(&h).await;
    h.req("POST", &f.route("build"), op, 503).await;
    let mut db = f.db().await;
    let gate: Option<String> =
        sqlx::query_scalar("SELECT build_id FROM mission_delivery_gate WHERE mission_id=?")
            .bind(&f.mid)
            .fetch_one(&mut db)
            .await
            .unwrap();
    assert!(gate.is_none());
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM build_authorizations")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn collisions_and_changed_registered_identity_require_intervention() {
    for changed_root in [false, true] {
        let f = Fixture::new().await;
        let s = f.service().await;
        let h = Http::new(s.clone()).await;
        let op = f.review(&h).await;
        let accepted = h.req("POST", &f.route("build"), op.clone(), 202).await;
        let (pid, root) = f.roots.first_key_value().unwrap();
        let branch = accepted["projects"][0]["branch"].as_str().unwrap();
        if changed_root {
            fs::rename(root, f.base.join("old-root")).unwrap();
            fs::create_dir(root).unwrap();
            git(root, &["init", "-q", "-b", "main"]);
            git(root, &["commit", "--allow-empty", "-qm", "unrelated"]);
        } else {
            git(root, &["branch", branch]);
        }
        let w = Worker::start(s.clone());
        let state = state(&s, &f.mid, B::Failed).await;
        w.stop().await;
        assert!(!f.tree(pid).exists());
        let code = if changed_root {
            sakti_protocol::BuildPreparationError::ProjectUnavailable
        } else {
            sakti_protocol::BuildPreparationError::BranchTaken
        };
        assert_eq!(state.projects[0].error_code, Some(code));
        assert_eq!(
            state.projects[1].status,
            sakti_protocol::WorktreePreparationStatus::Ready
        );
        assert_eq!(
            h.req("POST", &f.route("build"), op, 200).await["build_id"],
            accepted["build_id"]
        );
    }
}

#[tokio::test]
async fn startup_audit_preserves_clean_advance_and_dirty_worktree() {
    let f = Fixture::new().await;
    let s = f.service().await;
    let h = Http::new(s.clone()).await;
    let op = f.review(&h).await;
    h.req("POST", &f.route("build"), op, 202).await;
    let w = Worker::start(s.clone());
    state(&s, &f.mid, B::Ready).await;
    w.stop().await;
    let first = f.tree(f.roots.keys().next().unwrap());
    assert!(!first.join(".agents/missions").exists());
    let base = git(&first, &["rev-parse", "HEAD"]);
    git(
        &first,
        &[
            "commit",
            "--allow-empty",
            "-qm",
            "user advanced managed branch",
        ],
    );
    let commit = git(&first, &["rev-parse", "HEAD"]);
    // A Host crash can leave the Build preparing while its members are ready.
    sqlx::query("UPDATE build_authorizations SET state='preparing'")
        .execute(&mut f.db().await)
        .await
        .unwrap();
    let restarted = f.service().await;
    let interrupted = state(&restarted, &f.mid, B::Interrupted).await;
    let h = Http::new(restarted.clone()).await;
    h.req(
        "POST",
        &f.route("build/retry"),
        json!({ "request_id": Uuid::new_v4().to_string(), "expected_build_id": interrupted.build_id }),
        202,
    )
    .await;
    let w = Worker::start(restarted.clone());
    let b = state(&restarted, &f.mid, B::Ready).await;
    w.stop().await;
    assert_eq!(b.projects[0].base_commit, base);
    assert_eq!(commit, git(&first, &["rev-parse", "HEAD"]));
    assert!(!first.join(".agents/missions").exists());

    let dirty = first.join("local-notes.txt");
    fs::write(&dirty, "keep this work").unwrap();
    let restarted = f.service().await;
    let w = Worker::start(restarted.clone());
    let b = state(&restarted, &f.mid, B::Failed).await;
    w.stop().await;
    assert_eq!(
        b.projects[0].status,
        sakti_protocol::WorktreePreparationStatus::NeedsAttention
    );
    assert_eq!(commit, git(&first, &["rev-parse", "HEAD"]));
    assert_eq!(fs::read_to_string(dirty).unwrap(), "keep this work");
}

#[tokio::test]
async fn edit_during_base_validation_cannot_authorize_stale_revision() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let mut f = Fixture::new().await;
    let flag = Arc::new(AtomicBool::new(false));
    let db = f.data.join("host.sqlite3");
    let old = f.ports.project_location.clone();
    f.ports.project_location = {
        let flag = flag.clone();
        Arc::new(move |id| {
            let result = old(id);
            let db = db.clone();
            let flag = flag.clone();
            Box::pin(async move {
                let root = result.await?;
                if flag.swap(false, Ordering::SeqCst) {
                    sqlx::query("UPDATE mission_delivery_gate SET spec_revision=2")
                        .execute(&mut fixture_database(&db).await)
                        .await
                        .unwrap();
                }
                Ok(root)
            })
        })
    };
    let h = Http::new(f.service().await).await;
    let op = f.review(&h).await;
    flag.store(true, Ordering::SeqCst);
    assert_eq!(
        h.req("POST", &f.route("build"), op, 422).await["code"],
        "specification_not_approved"
    );
    let locked: Option<String> = sqlx::query_scalar("SELECT build_id FROM mission_delivery_gate")
        .fetch_one(&mut f.db().await)
        .await
        .unwrap();
    assert!(locked.is_none());
    assert!(!f.data.join("missions").exists());
}

#[tokio::test]
async fn malformed_and_oversized_requests_do_not_touch_gate() {
    let f = Fixture::new().await;
    let h = Http::new(f.service().await).await;
    let mut op = f.review(&h).await;
    let path = f.route("build");
    let mut changed = op.clone();
    changed["projects"].as_array_mut().unwrap().reverse();
    h.req("POST", &path, changed, 400).await;
    op["extra"] = json!(true);
    h.req("POST", &path, op, 400).await;
    h.req("POST", &path, json!({ "huge": "a".repeat(70*1024) }), 413)
        .await;
    h.req("GET", "/v1/missions/not-a-uuid/build", Value::Null, 400)
        .await;
    h.req("GET", &f.route("build"), Value::Null, 404).await;
}

#[tokio::test]
async fn configured_checkout_driver_is_refused_not_executed() {
    let f = Fixture::with_first_repo(|root, _| {
        fs::write(root.join(".gitattributes"), "README filter=managed-test\n").unwrap();
    })
    .await;
    let s = f.service().await;
    let h = Http::new(s.clone()).await;
    let root = f.roots.values().next().unwrap();
    let marker = f.base.join("unexpected-driver");
    git(
        root,
        &[
            "config",
            "filter.managed-test.smudge",
            &format!("touch {}; cat", marker.display()),
        ],
    );
    let op = f.review(&h).await;
    h.req("POST", &f.route("build"), op, 202).await;
    let w = Worker::start(s.clone());
    let b = state(&s, &f.mid, B::Failed).await;
    w.stop().await;
    assert_eq!(
        b.projects[0].error_code,
        Some(sakti_protocol::BuildPreparationError::GitFailed)
    );
    assert!(!marker.exists());
}
