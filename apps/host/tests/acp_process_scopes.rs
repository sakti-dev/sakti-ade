#![allow(dead_code, unused_imports)]
#[path = "../src/agents/mod.rs"]
mod agents;
#[path = "../src/missions/build/mod.rs"]
mod builds;
#[path = "../src/harnesses/mod.rs"]
mod harnesses;
#[path = "../src/missions/contract/mod.rs"]
mod lifecycle_contract;
mod mission_diff_fixtures;
#[path = "../src/missions/diffs/mod.rs"]
mod mission_diffs;
#[path = "../src/plan/mod.rs"]
mod plan;
#[path = "../src/projects/mod.rs"]
mod projects;
#[path = "../src/missions/work_slices/mod.rs"]
mod work_slices;
#[path = "../src/workers/execution/mod.rs"]
mod worker_execution;
mod worker_execution_fixtures;
#[allow(dead_code, reason = "Shared by Worker adapter tests")]
#[path = "../src/workers/contract/mod.rs"]
mod worker_runtime_contract;

#[allow(dead_code, reason = "Standalone tests mount selected Host modules")]
#[path = "../src/db/shared.rs"]
mod db;
use harnesses::catalog;
use harnesses::process::{
    Tree,
    scopes::{self, Live, Manager, Receipt},
};
use harnesses::{recover_owned_scopes, worker_scope_proven_empty};
use reylo::sqlx;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{process::Command, sync::watch};
use worker_execution::WorkerPort;
use worker_execution_fixtures::{Case, id, start, stop, wait, wait_async};

#[derive(Default)]
struct View {
    offline: bool,
    migration_failed: bool,
    denied: bool,
    stuck: bool,
    wrong_pid: bool,
    live: Option<Live>,
    unit: Option<String>,
    kills: usize,
    starts: usize,
}

#[derive(Default)]
struct Fake(Mutex<View>);

impl Manager for Fake {
    fn available(&self) -> bool {
        !self.0.lock().unwrap().offline
    }
    fn start(&self, receipt: &Receipt, _pid: u32) -> io::Result<()> {
        let mut view = self.0.lock().unwrap();
        view.starts += 1;
        if view.migration_failed {
            return Err(io::Error::other("no migration"));
        }
        view.unit = Some(receipt.unit.clone());
        view.live = Some(Live {
            invocation: uuid::Uuid::new_v4().simple().to_string(),
            group: format!("/user.slice/{}/{}", receipt.slice(), receipt.unit),
            populated: true,
        });
        Ok(())
    }
    fn inspect(&self, receipt: &Receipt, pid: Option<u32>) -> io::Result<Option<Live>> {
        let view = self.0.lock().unwrap();
        if view.offline || (pid.is_some() && view.wrong_pid) {
            return Err(io::Error::other("unverified"));
        }
        if view.live.is_some() {
            assert_eq!(view.unit.as_deref(), Some(receipt.unit.as_str()));
        }
        Ok(view.live.clone())
    }
    fn kill(&self, receipt: &Receipt) -> io::Result<()> {
        let mut view = self.0.lock().unwrap();
        assert_eq!(view.unit.as_deref(), Some(receipt.unit.as_str()));
        view.kills += 1;
        if view.denied {
            return Err(io::Error::other("denied"));
        }
        if !view.stuck {
            view.live = None;
        }
        Ok(())
    }
}

fn fake(root: &Path) -> Arc<Fake> {
    let manager = Arc::new(Fake::default());
    scopes::recover(root, manager.clone()).unwrap();
    manager
}

fn peer(root: &Path) -> Command {
    let mut cmd = Command::new("python3");
    cmd.arg("-c")
        .arg(include_str!("acp_process_scope_fixtures/peer.py"))
        .arg(root)
        .current_dir(root);
    cmd
}

fn receipt(root: &Path, op: &str) -> PathBuf {
    root.join("acp-scopes").join(format!("worker-{op}.json"))
}

#[tokio::test]
async fn denied_admission_never_executes_or_switches_backends() {
    for missing_pid in [true, false] {
        let f = Case::new(&["api"]).await;
        let m = fake(&f.data);
        let op = id();
        {
            let mut v = m.0.lock().unwrap();
            v.migration_failed = !missing_pid;
            v.wrong_pid = missing_pid;
        }
        assert!(Tree::managed(peer(&f.data), &f.data, Some(&op)).is_err());
        assert!(!f.data.join("provider").exists());
        assert_eq!(m.0.lock().unwrap().starts, 1);
        assert_eq!(m.0.lock().unwrap().kills, 0);
        if missing_pid {
            assert!(scopes::recover(&f.data, m.clone()).is_err());
            assert!(worker_scope_proven_empty(&f.data, &op).is_err());
            m.0.lock().unwrap().live = None;
            scopes::recover(&f.data, m.clone()).unwrap();
            assert_eq!(worker_scope_proven_empty(&f.data, &op).unwrap(), Some(true));
        }
    }
}

#[tokio::test]
async fn durable_binding_before_exec_and_no_recovery_during_live_launch() {
    let f = Case::new(&["api"]).await;
    let m = fake(&f.data);
    let op = id();
    assert_eq!(worker_scope_proven_empty(&f.data, &op).unwrap(), None);
    let tree = Tree::managed(peer(&f.data), &f.data, Some(&op)).unwrap();
    tree.verify().unwrap();
    assert_eq!(
        worker_scope_proven_empty(&f.data, &op).unwrap(),
        Some(false)
    );
    assert!(scopes::recover(&f.data, m.clone()).is_err());
    assert_eq!(m.0.lock().unwrap().kills, 0);
    wait(|| f.data.join("grandchild").is_file()).await;
    assert!(!f.data.join("prompt").exists());
    m.0.lock().unwrap().wrong_pid = true;
    assert!(tree.verify().is_err());
    assert!(!f.data.join("prompt").exists());
    tree.reap().await.unwrap();
    assert_eq!(worker_scope_proven_empty(&f.data, &op).unwrap(), Some(true));
    assert_eq!(m.0.lock().unwrap().kills, 1);
}

#[tokio::test]
async fn lost_manager_replacement_and_other_root_never_authorize_kill() {
    let (a, b) = (Case::new(&["a"]).await, Case::new(&["b"]).await);
    let m = fake(&a.data);
    let other = fake(&b.data);
    let op = id();
    let tree = Tree::managed(peer(&a.data), &a.data, Some(&op)).unwrap();
    m.0.lock().unwrap().offline = true;
    assert!(tree.reap().await.is_err());
    assert!(scopes::recover(&a.data, m.clone()).is_err());
    assert!(Tree::managed(peer(&a.data), &a.data, None).is_err());
    let original = receipt(&a.data, &op);
    let contents = fs::read(&original).unwrap();
    fs::copy(&original, receipt(&b.data, &op)).unwrap();
    assert!(scopes::recover(&b.data, other.clone()).is_err());
    assert_eq!(other.0.lock().unwrap().kills, 0);
    {
        let mut v = m.0.lock().unwrap();
        v.offline = false;
        v.live.as_mut().unwrap().invocation = uuid::Uuid::new_v4().simple().to_string();
    }
    assert!(scopes::recover(&a.data, m.clone()).is_err());
    assert_eq!(m.0.lock().unwrap().kills, 0);
    assert_eq!(fs::read(&original).unwrap(), contents);
    // Boot rollover cannot authorize killing a replacement.
    let mut previous: serde_json::Value = serde_json::from_slice(&contents).unwrap();
    previous["boot"] = id().into();
    fs::write(original, previous.to_string()).unwrap();
    scopes::recover(&a.data, m.clone()).unwrap();
    assert_eq!(m.0.lock().unwrap().kills, 0);
    assert_eq!(worker_scope_proven_empty(&a.data, &op).unwrap(), Some(true));
}

#[tokio::test]
async fn unsupported_before_launch_keeps_group_only_supervision() {
    let f = Case::new(&["api"]).await;
    let m = Arc::new(Fake::default());
    m.0.lock().unwrap().offline = true;
    scopes::recover(&f.data, m.clone()).unwrap();
    let op = id();
    let tree = Tree::managed(peer(&f.data), &f.data, Some(&op)).unwrap();
    wait(|| f.data.join("grandchild").exists()).await;
    let pid = tree.child.id().unwrap();
    assert_eq!(unsafe { libc::getpgid(pid as i32) }, pid as i32);
    tree.reap().await.unwrap();
    assert_eq!(worker_scope_proven_empty(&f.data, &op).unwrap(), None);
    assert_eq!(m.0.lock().unwrap().starts, 0);
}

fn parked() -> WorkerPort {
    Arc::new(|_, _, _| panic!("unexpected replay"))
}

#[tokio::test]
async fn cleanup_failure_holds_a_worker_even_without_a_recorded_group() {
    let f = Case::new(&["api"]).await;
    let attempt = f.reserve("api").await;
    let m = fake(&f.data);
    m.0.lock().unwrap().denied = true;
    let service = f
        .service(Arc::new(|run, _, _| {
            Box::pin(async move {
                let tree = Tree::managed(
                    peer(&run.data_root),
                    &run.data_root,
                    Some(&run.operation_id),
                )
                .unwrap();
                assert!(tree.reap().await.is_err());
                // Even losing ReapFailed cannot free an unproven slot.
                Ok(())
            })
        }))
        .await;
    let pump = start(&service);
    f.wait(&attempt, "needs_attention").await;
    stop(pump).await;
    let db = f.db().await;
    let (op, reaped): (String, bool) =
        sqlx::query_as("SELECT operation_id,reaped FROM worker_runs")
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(!reaped);
    drop(f.service(parked()).await);
    let reaped: bool = sqlx::query_scalar("SELECT reaped FROM worker_runs")
        .fetch_one(&db)
        .await
        .unwrap();
    assert!(!reaped);
    m.0.lock().unwrap().denied = false;
    scopes::recover(&f.data, m.clone()).unwrap();
    assert_eq!(worker_scope_proven_empty(&f.data, &op).unwrap(), Some(true));
    drop(f.service(parked()).await);
    let reaped: bool = sqlx::query_scalar("SELECT reaped FROM worker_runs")
        .fetch_one(&db)
        .await
        .unwrap();
    assert!(reaped);
    assert_eq!(f.count("lifecycle_completed_attempts").await, 0);
}

fn install_peer(f: &Case) {
    use sha2::{Digest, Sha256};
    let bin = f.peer("full_access");
    let script = include_bytes!("acp_process_scope_fixtures/peer.py");
    fs::write(bin.join("vibe-acp"), script).unwrap();
    let active = f.data.join("harnesses/mistral-vibe/active.json");
    let mut value: serde_json::Value = serde_json::from_slice(&fs::read(&active).unwrap()).unwrap();
    value["sha256"] = format!("{:x}", Sha256::digest(script)).into();
    fs::write(active, value.to_string()).unwrap();
}

#[tokio::test]
async fn managed_worker_cancel_and_shutdown_reap_all_three_members() {
    for shutdown in [false, true] {
        let f = Case::new(&["api"]).await;
        f.reserve("api").await;
        let manager = fake(&f.data);
        install_peer(&f);
        let h = harnesses::open(&f.data).unwrap();
        let service = f.service(worker_execution::managed_port(h.clone())).await;
        let pump = start(&service);
        wait(|| f.data.join("prompt").exists()).await;
        if shutdown {
            h.shutdown().await.unwrap();
        }
        stop(pump).await;
        let db = f.db().await;
        let row: (String, bool, String) =
            sqlx::query_as("SELECT operation_id,reaped,dispatch FROM worker_runs")
                .fetch_one(&db)
                .await
                .unwrap();
        assert!(row.1);
        assert_eq!(row.2, "dispatched");
        assert_eq!(
            worker_scope_proven_empty(&f.data, &row.0).unwrap(),
            Some(true)
        );
        assert_eq!(manager.0.lock().unwrap().kills, 1);
        for name in ["provider", "child", "grandchild"] {
            let pid = fs::read_to_string(f.data.join(name)).unwrap();
            assert!(!PathBuf::from(format!("/proc/{pid}")).exists());
        }
    }
}

#[tokio::test]
async fn managed_vibe_worker_reports_once_without_codedb_pin() {
    vibe_lifecycle(false).await;
}

#[tokio::test]
async fn managed_vibe_worker_joins_lifecycle_and_codedb() {
    vibe_lifecycle(true).await;
}

async fn vibe_lifecycle(codedb: bool) {
    use std::os::unix::fs::PermissionsExt;

    let f = Case::for_bridge(&["api"]).await;
    let attempt = f.reserve("api").await;
    let manager = fake(&f.data);
    install_peer(&f);
    let active: serde_json::Value = serde_json::from_slice(
        &fs::read(f.data.join("harnesses/mistral-vibe/active.json")).unwrap(),
    )
    .unwrap();
    let op = active["op"].as_str().unwrap();
    let mode = f
        .data
        .join("harnesses/mistral-vibe/versions")
        .join(op)
        .join(".venv/bin/mode");
    fs::write(
        mode,
        if codedb {
            "lifecycle-codedb"
        } else {
            "lifecycle-scope"
        },
    )
    .unwrap();
    let tree = f.path(&attempt);
    let peer = f.data.join("tools/bin/codedb");
    let _guard = if codedb {
        let python = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .filter(|p| p.is_absolute())
            .map(|p| p.join("python3"))
            .find(|p| p.is_file())
            .unwrap();
        fs::create_dir_all(peer.parent().unwrap()).unwrap();
        fs::write(
            &peer,
            format!(
                "#!{}\n{}",
                python.display(),
                include_str!("acp_process_scope_fixtures/codedb.py")
            ),
        )
        .unwrap();
        fs::set_permissions(&peer, fs::Permissions::from_mode(0o700)).unwrap();
        Some(harnesses::vibe_codedb_command::fixture::arm(
            &f.data, &tree, &peer,
        ))
    } else {
        None
    };
    let h = harnesses::open(&f.data).unwrap();
    let service = f.service(worker_execution::managed_port(h.clone())).await;
    let db = f.db().await;
    sqlx::raw_sql(include_str!("fixtures/schema/toolkit-lifecycle.sql"))
        .execute(&db)
        .await
        .unwrap();
    let pump = start(&service);
    wait_async(|| async {
        f.data.join("lifecycle-report").exists()
            && sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM worker_runs WHERE attempt_id=? AND reaped=1)",
            )
            .bind(&attempt)
            .fetch_one(&db)
            .await
            .unwrap()
    })
    .await;
    stop(pump).await;
    h.shutdown().await.unwrap();

    let (operation, observed_attempt, report, reaped, dispatched): (
        String,
        String,
        String,
        bool,
        String,
    ) = sqlx::query_as(
        "SELECT r.operation_id,r.attempt_id,r.report,w.reaped,w.dispatch
         FROM toolkit_worker_reports r JOIN worker_runs w USING(operation_id,attempt_id)",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(observed_attempt, attempt);
    assert!(report.contains("scoped worker report"));
    assert_eq!(f.count("toolkit_worker_reports").await, 1);
    assert_eq!(f.count("toolkit_receipts").await, 1);
    assert!(reaped);
    assert_eq!(dispatched, "dispatched");
    assert_eq!(
        worker_scope_proven_empty(&f.data, &operation).unwrap(),
        Some(true)
    );
    assert!(manager.0.lock().unwrap().kills >= 1);
}

#[tokio::test]
async fn missing_receipt_is_not_legacy_and_never_authorizes_dispatch() {
    let f = Case::new(&["api"]).await;
    let m = fake(&f.data);
    let op = id();
    let tree = Tree::managed(peer(&f.data), &f.data, Some(&op)).unwrap();
    wait(|| f.data.join("grandchild").exists()).await;
    fs::remove_file(receipt(&f.data, &op)).unwrap();
    assert!(tree.verify().is_err());
    assert!(tree.reap().await.is_err());
    assert!(worker_scope_proven_empty(&f.data, &op).is_err());
    assert!(scopes::recover(&f.data, m.clone()).is_err());
    assert_eq!(m.0.lock().unwrap().kills, 0);
    assert!(!f.data.join("prompt").exists());
}

#[tokio::test]
async fn successful_kill_is_not_empty_proof_and_restart_finishes_once() {
    let f = Case::new(&["api"]).await;
    let m = fake(&f.data);
    let op = id();
    let tree = Tree::managed(peer(&f.data), &f.data, Some(&op)).unwrap();
    m.0.lock().unwrap().stuck = true;
    assert!(tree.reap().await.is_err());
    assert_eq!(
        worker_scope_proven_empty(&f.data, &op).unwrap(),
        Some(false)
    );
    assert!(Tree::managed(peer(&f.data), &f.data, Some(&op)).is_err());
    assert_eq!(m.0.lock().unwrap().starts, 1);
    // A late exit between kill and proof is resolved by authoritative
    // absence; no second signal or duplicate dispatch is necessary.
    m.0.lock().unwrap().live = None;
    scopes::recover(&f.data, m.clone()).unwrap();
    scopes::recover(&f.data, m.clone()).unwrap();
    assert_eq!(m.0.lock().unwrap().kills, 1);
    assert_eq!(worker_scope_proven_empty(&f.data, &op).unwrap(), Some(true));
}

#[tokio::test]
async fn dropping_the_adapter_reaps_and_does_not_leak_a_live_scope() {
    let f = Case::new(&["api"]).await;
    let m = fake(&f.data);
    let op = id();
    let tree = Tree::managed(peer(&f.data), &f.data, Some(&op)).unwrap();
    wait(|| f.data.join("grandchild").exists()).await;
    drop(tree);
    assert_eq!(worker_scope_proven_empty(&f.data, &op).unwrap(), Some(true));
    assert_eq!(m.0.lock().unwrap().kills, 1);
    for name in ["provider", "child", "grandchild"] {
        let pid = fs::read_to_string(f.data.join(name)).unwrap();
        assert!(!PathBuf::from(format!("/proc/{pid}")).exists());
    }
}

fn locked(root: &Path) -> fs::File {
    let lock = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("host.lock"))
        .unwrap();
    lock.try_lock().unwrap();
    recover_owned_scopes(root).unwrap();
    lock
}

fn membership(root: &Path, op: &str) -> String {
    let record: serde_json::Value =
        serde_json::from_slice(&fs::read(receipt(root, op)).unwrap()).unwrap();
    let group = record["group"].as_str().unwrap();
    let unit = record["unit"].as_str().unwrap();
    assert!(group.ends_with(&format!("/{unit}")));
    assert_eq!(record["invocation"].as_str().unwrap().len(), 32);
    let expected = format!("0::{group}");
    assert_ne!(
        fs::read_to_string("/proc/self/cgroup").unwrap().trim(),
        expected
    );
    for name in ["provider", "child", "grandchild"] {
        let pid = fs::read_to_string(root.join(name)).unwrap();
        let path = format!("/proc/{pid}/cgroup");
        assert_eq!(fs::read_to_string(path).unwrap().trim(), expected);
    }
    group.into()
}

#[tokio::test]
#[ignore = "requires a delegated Linux cgroup v2 user manager; fallback must fail this test"]
async fn real_user_manager_crash() {
    const CHILD: &str = "SAKTI_SCOPE_TEST_CHILD";
    if let Some(data) = std::env::var_os(CHILD) {
        let root = PathBuf::from(data);
        let _lock = locked(&root);
        let h = harnesses::open(&root).unwrap();
        let service = worker_execution::open(root, worker_execution::managed_port(h)).unwrap();
        let (_tx, rx) = watch::channel(false);
        service.run_pending(rx).await.unwrap();
        return;
    }

    let (f, other) = (Case::new(&["api"]).await, Case::new(&["api"]).await);
    let attempt = f.reserve("api").await;
    drop(f.service(parked()).await);
    install_peer(&f);
    fs::write(f.data.join("require-membership"), "").unwrap();
    fs::write(other.data.join("require-membership"), "").unwrap();
    let _other = locked(&other.data);
    let op2 = id();
    let sibling = Tree::managed(peer(&other.data), &other.data, Some(&op2)).unwrap();
    wait(|| other.data.join("grandchild").is_file()).await;
    let adjacent = membership(&other.data, &op2);
    let mut host = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "real_user_manager_crash",
            "--ignored",
            "--nocapture",
        ])
        .env(CHILD, &f.data)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    wait(|| f.data.join("prompt").exists()).await;
    let db = f.db().await;
    let op: String = sqlx::query_scalar("SELECT operation_id FROM worker_runs")
        .fetch_one(&db)
        .await
        .unwrap();
    let group = membership(&f.data, &op);
    assert_ne!(group, adjacent);
    host.kill().await.unwrap();
    // Vibe's PDEATHSIG takes the direct process but not its descendants.
    let survivor = fs::read_to_string(f.data.join("grandchild")).unwrap();
    let actual = fs::read_to_string(format!("/proc/{survivor}/cgroup")).unwrap();
    assert_eq!(actual.trim(), format!("0::{group}"));
    assert_eq!(
        worker_scope_proven_empty(&f.data, &op).unwrap(),
        Some(false)
    );
    let sent: String = sqlx::query_scalar("SELECT dispatch FROM worker_runs")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(sent, "dispatched");
    // Model an ambiguous durable send and a recycled numeric group only after
    // proving the real managed peer traversed both gates and read the prompt.
    let reused = sibling.child.id().unwrap();
    sqlx::query("UPDATE worker_runs SET dispatch='unknown',process_group=?")
        .bind(i64::from(reused))
        .execute(&db)
        .await
        .unwrap();
    let _restart = locked(&f.data);
    assert_eq!(worker_scope_proven_empty(&f.data, &op).unwrap(), Some(true));
    let events = format!("/sys/fs/cgroup{group}/cgroup.events");
    match fs::read_to_string(events) {
        Ok(text) => assert!(text.lines().any(|s| s == "populated 0")),
        Err(e) => assert_eq!(e.kind(), io::ErrorKind::NotFound),
    }
    let service = f.service(parked()).await;
    f.wait(&attempt, "interrupted").await;
    let row: (bool, String) = sqlx::query_as("SELECT reaped,error_code FROM worker_runs")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(row, (true, "dispatch_uncertain".into()));
    service
        .resume(mission_diff_fixtures::MISSION, &id())
        .await
        .unwrap();
    f.release_gate().await;
    let pump = start(&service);
    tokio::time::sleep(Duration::from_millis(250)).await;
    stop(pump).await;
    assert_eq!(f.count("worker_runs").await, 1);
    assert_eq!(membership(&other.data, &op2), adjacent);
    sibling.verify().unwrap();
    sibling.reap().await.unwrap();
    assert_eq!(
        worker_scope_proven_empty(&other.data, &op2).unwrap(),
        Some(true)
    );
}

#[path = "acp_process_scope_fixtures/required.rs"]
mod required;
