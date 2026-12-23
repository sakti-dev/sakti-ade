//! Synthetic manager cases use a single harmless direct child. The real
//! manager cases below, not the replay, attest kernel membership and adoption.
use super::*;
use sakti_runtime_contract::RunErrorCode as Code;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

fn leaf(root: &Path, op: &str) -> Command {
    let mut cmd = Command::new("python3");
    cmd.arg("-c")
        .arg(
            "import sys, time, pathlib; pathlib.Path(sys.argv[1]).write_text('started'); time.sleep(60)",
        )
        .arg(root.join(op))
        .current_dir(root);
    cmd
}

fn launch(root: &Path, op: &str) -> Result<Tree, Code> {
    Tree::required_worker_scope(leaf(root, op), root, op)
}

#[tokio::test]
async fn admission_requires_a_manager_and_verified_binding() {
    let f = Case::new(&["api"]).await;
    let manager = Arc::new(Fake::default());
    manager.0.lock().unwrap().offline = true;
    scopes::recover(&f.data, manager.clone()).unwrap();
    let op = id();
    assert!(matches!(launch(&f.data, &op), Err(Code::PolicyUnsupported)));
    assert!(!f.data.join(&op).exists());
    assert!(!receipt(&f.data, &op).exists());
    assert_eq!(manager.0.lock().unwrap().starts, 0);

    for admission in [false, true] {
        let f = Case::new(&["api"]).await;
        let manager = fake(&f.data);
        let op = id();
        {
            let mut v = manager.0.lock().unwrap();
            v.migration_failed = admission;
            v.wrong_pid = !admission;
        }
        assert!(matches!(launch(&f.data, &op), Err(Code::Cancelled)));
        assert!(!f.data.join(&op).exists());
        assert!(receipt(&f.data, &op).exists());
        assert!(worker_scope_proven_empty(&f.data, &op).is_err());
        assert_eq!(manager.0.lock().unwrap().kills, 0);
        assert!(launch(&f.data, &op).is_err());
    }

    // The gate succeeded, then exec failed. A bound receipt alone is not
    // proof of cleanup; wait for independent startup reconciliation.
    let f = Case::new(&["api"]).await;
    let manager = fake(&f.data);
    let op = id();
    let missing = Command::new(f.data.join("missing-provider"));
    assert!(matches!(
        Tree::required_worker_scope(missing, &f.data, &op),
        Err(Code::Cancelled)
    ));
    assert!(record(&f.data, &op)["invocation"].is_string());
    assert_eq!(record(&f.data, &op)["empty"], false);
    assert!(worker_scope_proven_empty(&f.data, &op).is_err());
    manager.0.lock().unwrap().live = None;
    scopes::recover(&f.data, manager).unwrap();
    assert_eq!(worker_scope_proven_empty(&f.data, &op).unwrap(), Some(true));
}

#[derive(Clone, Copy, Default)]
enum Fault {
    #[default]
    None,
    Membership,
    Invocation,
    Kill,
    Proof,
    Stuck,
    Pause,
}

#[derive(Default)]
struct Entry {
    fault: Fault,
    live: Option<Live>,
    kills: usize,
}

#[derive(Default)]
struct Multi {
    units: Mutex<HashMap<String, Entry>>,
    paused: AtomicBool,
    release: AtomicBool,
}

impl Multi {
    fn installed(root: &Path) -> Arc<Self> {
        let m = Arc::new(Self::default());
        scopes::recover(root, m.clone()).unwrap();
        m
    }

    fn fault(&self, unit: &str, fault: Fault) {
        self.units.lock().unwrap().get_mut(unit).unwrap().fault = fault;
    }

    fn kills(&self, unit: &str) -> usize {
        self.units.lock().unwrap()[unit].kills
    }
}

impl Manager for Multi {
    fn available(&self) -> bool {
        true
    }

    fn start(&self, r: &Receipt, _: u32) -> io::Result<()> {
        let entry = Entry {
            live: Some(Live {
                invocation: uuid::Uuid::new_v4().simple().to_string(),
                group: format!("/user.slice/{}/{}", r.slice(), r.unit),
                populated: true,
            }),
            ..Entry::default()
        };
        assert!(
            self.units
                .lock()
                .unwrap()
                .insert(r.unit.clone(), entry)
                .is_none()
        );
        Ok(())
    }

    fn inspect(&self, r: &Receipt, pid: Option<u32>) -> io::Result<Option<Live>> {
        let state = self.units.lock().unwrap();
        let entry = &state[&r.unit];
        let mut live = entry.live.clone();
        match entry.fault {
            Fault::Membership if pid.is_some() => return Err(io::Error::other("membership")),
            Fault::Invocation => {
                if let Some(view) = &mut live {
                    view.invocation = uuid::Uuid::new_v4().simple().to_string();
                }
            }
            Fault::Proof if entry.kills > 0 => return Err(io::Error::other("proof")),
            _ => {}
        }
        Ok(live)
    }

    fn kill(&self, r: &Receipt) -> io::Result<()> {
        let fault = {
            let mut state = self.units.lock().unwrap();
            let entry = state.get_mut(&r.unit).unwrap();
            entry.kills += 1;
            entry.fault
        };
        match fault {
            Fault::Kill => return Err(io::Error::other("kill")),
            Fault::Stuck => return Ok(()),
            Fault::Pause => {
                self.paused.store(true, Ordering::Release);
                let end = std::time::Instant::now() + Duration::from_secs(3);
                while !self.release.load(Ordering::Acquire) {
                    if std::time::Instant::now() > end {
                        return Err(io::Error::other("deadline"));
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            _ => {}
        }
        self.units.lock().unwrap().get_mut(&r.unit).unwrap().live = None;
        Ok(())
    }
}

fn record(root: &Path, op: &str) -> serde_json::Value {
    serde_json::from_slice(&fs::read(receipt(root, op)).unwrap()).unwrap()
}

fn unit(root: &Path, op: &str) -> String {
    record(root, op)["unit"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn bad_operation_never_releases_its_slot_or_poison_siblings() {
    for fault in [
        Fault::Membership,
        Fault::Invocation,
        Fault::Kill,
        Fault::Proof,
        Fault::Stuck,
    ] {
        let f = Case::new(&["api"]).await;
        let m = Multi::installed(&f.data);
        let (a, b) = (id(), id());
        let one = launch(&f.data, &a).unwrap();
        let two = launch(&f.data, &b).unwrap();
        assert!(
            one.child.stdin.is_some() && one.child.stdout.is_some() && one.child.stderr.is_some()
        );
        let first = unit(&f.data, &a);
        let second = unit(&f.data, &b);
        assert_ne!(first, second);
        m.fault(&first, fault);
        if matches!(fault, Fault::Membership | Fault::Invocation) {
            assert!(matches!(one.verify(), Err(Code::Cancelled)));
        }
        assert!(matches!(one.reap().await, Err(Code::Cancelled)));
        assert_eq!(record(&f.data, &a)["empty"], false);
        assert!(!matches!(
            worker_scope_proven_empty(&f.data, &a),
            Ok(Some(true))
        ));
        assert!(launch(&f.data, &a).is_err());
        if matches!(fault, Fault::Invocation) {
            assert_eq!(m.kills(&first), 0);
        }
        assert_eq!(m.kills(&second), 0);
        two.verify().unwrap();
        two.reap().await.unwrap();
        assert_eq!(worker_scope_proven_empty(&f.data, &b).unwrap(), Some(true));
        // An unrelated new operation can also launch after the fault.
        launch(&f.data, &id()).unwrap().reap().await.unwrap();
        if matches!(fault, Fault::Invocation | Fault::Kill | Fault::Proof) {
            scopes::recover(&f.data, m.clone()).unwrap();
            assert_eq!(record(&f.data, &a)["empty"], false);
        }
        m.fault(&first, Fault::None);
        scopes::recover(&f.data, m.clone()).unwrap();
        assert_eq!(worker_scope_proven_empty(&f.data, &a).unwrap(), Some(true));
    }
}

#[tokio::test]
async fn abandoned_reap_has_one_owner_and_never_blocks_the_executor() {
    let f = Case::new(&["api"]).await;
    let m = Multi::installed(&f.data);
    let op = id();
    let tree = launch(&f.data, &op).unwrap();
    let pid = tree.child.id().unwrap();
    let name = unit(&f.data, &op);
    m.fault(&name, Fault::Pause);
    let reap = tokio::spawn(tree.reap());
    wait(|| m.paused.load(Ordering::Acquire)).await;
    assert!(!reap.is_finished());
    reap.abort();
    assert!(reap.await.unwrap_err().is_cancelled());
    assert_eq!(record(&f.data, &op)["empty"], false);
    assert!(scopes::recover(&f.data, m.clone()).is_err());
    m.release.store(true, Ordering::Release);
    wait(|| record(&f.data, &op)["empty"] == true).await;
    assert_eq!(m.kills(&name), 1);
    assert!(!PathBuf::from(format!("/proc/{pid}")).exists());
    let other = id();
    let tree = launch(&f.data, &other).unwrap();
    let pid = tree.child.id().unwrap();
    let name = unit(&f.data, &other);
    drop(tree);
    wait(|| record(&f.data, &other)["empty"] == true).await;
    assert_eq!(m.kills(&name), 1);
    assert!(!PathBuf::from(format!("/proc/{pid}")).exists());
}

#[tokio::test]
async fn inventory_or_owner_change_is_root_fatal() {
    for foreign_owner in [false, true] {
        let f = Case::new(&["api"]).await;
        let m = Multi::installed(&f.data);
        let op = id();
        let tree = launch(&f.data, &op).unwrap();
        let name = unit(&f.data, &op);
        if foreign_owner {
            fs::write(f.data.join("acp-scopes/owner"), b"{}").unwrap();
        } else {
            fs::remove_file(receipt(&f.data, &op).with_extension("launch")).unwrap();
        }
        assert!(tree.verify().is_err());
        assert!(tree.reap().await.is_err());
        assert_eq!(m.kills(&name), 0);
        assert!(launch(&f.data, &id()).is_err());
        assert!(scopes::recover(&f.data, m.clone()).is_err());
        assert_eq!(m.kills(&name), 0);
    }
}

async fn real_root(root: &Path) -> fs::File {
    let root = root.to_path_buf();
    tokio::task::spawn_blocking(move || locked(&root))
        .await
        .unwrap()
}

async fn jobs(root: &Path, operation: &str) -> Tree {
    let folder = root.join(operation);
    fs::create_dir(&folder).unwrap();
    let mut cmd = Command::new("python3");
    cmd.arg("-c")
        .arg(include_str!("jobs.py"))
        .arg(root)
        .arg(operation)
        .current_dir(root);
    let data = root.to_path_buf();
    let op = operation.to_owned();
    let tree = tokio::task::spawn_blocking(move || Tree::required_worker_scope(cmd, &data, &op))
        .await
        .unwrap()
        .unwrap();
    wait(|| folder.join("detached").exists() && folder.join("short").exists()).await;
    let direct = tree.child.id().unwrap();
    assert_eq!(read_pid(&folder, "direct"), direct);
    let detached = read_pid(&folder, "detached");
    // SAFETY: query-only, on the disposable fixture's reported child.
    assert_eq!(unsafe { libc::getsid(detached as i32) }, detached as i32);
    let short = read_pid(&folder, "short");
    let parent = format!("PPid:\t{}", std::process::id());
    wait(|| {
        fs::read_to_string(format!("/proc/{short}/status")).is_ok_and(|s| {
            s.lines().any(|line| line == parent)
                && s.lines().any(|line| line.starts_with("State:\tZ"))
        })
    })
    .await;
    tree
}

fn read_pid(folder: &Path, name: &str) -> u32 {
    fs::read_to_string(folder.join(name))
        .unwrap()
        .parse()
        .unwrap()
}

fn assert_drained(root: &Path, op: &str) {
    let row = record(root, op);
    assert_eq!(row["empty"], true);
    assert_eq!(worker_scope_proven_empty(root, op).unwrap(), Some(true));
    let group = row["group"].as_str().unwrap();
    match fs::read_to_string(format!("/sys/fs/cgroup{group}/cgroup.events")) {
        Ok(s) => assert!(s.lines().any(|line| line == "populated 0")),
        Err(e) => assert_eq!(e.kind(), io::ErrorKind::NotFound),
    }
    for name in ["direct", "group", "short", "detached"] {
        let pid = read_pid(&root.join(op), name);
        assert!(!Path::new(&format!("/proc/{pid}")).exists(), "{name}");
    }
}

#[tokio::test]
#[ignore = "requires delegated cgroup v2, user systemd and Python 3"]
async fn real_user_manager_mixed_jobs() {
    let f = Case::new(&["api"]).await;
    let root = &f.data;
    let _lock = real_root(root).await;
    let legacy = Tree::spawn(peer(root)).unwrap();
    wait(|| root.join("grandchild").exists()).await;
    let legacy_pid = legacy.child.id().unwrap();

    let (a, b, c) = (id(), id(), id());
    let one = jobs(root, &a).await;
    let mut two = jobs(root, &b).await;
    assert_ne!(unit(root, &a), unit(root, &b));
    // Simulate a caller cancelled before it can poll reap.
    drop(one.reap());
    wait(|| record(root, &a)["empty"] == true).await;
    assert_drained(root, &a);
    assert_eq!(record(root, &b)["empty"], false);
    two = tokio::task::spawn_blocking(move || {
        two.verify().unwrap();
        two
    })
    .await
    .unwrap();
    // A successful direct exit is not cleanup: a new session is still live.
    fs::write(root.join(&b).join("done"), "").unwrap();
    assert!(two.child.wait().await.unwrap().success());
    assert_eq!(record(root, &b)["empty"], false);
    two.reap().await.unwrap();
    assert_drained(root, &b);

    let three = jobs(root, &c).await;
    three.reap().await.unwrap();
    assert_drained(root, &c);
    assert!(Path::new(&format!("/proc/{legacy_pid}")).exists());
    legacy.reap().await.unwrap();
    assert!(!Path::new(&format!("/proc/{legacy_pid}")).exists());
}

#[tokio::test]
#[ignore = "requires delegated cgroup v2, user systemd and Python 3"]
async fn real_user_manager_detached_crash() {
    const CHILD: &str = "SAKTI_DETACHED_SCOPE_CHILD";
    const OP: &str = "SAKTI_DETACHED_SCOPE_OPERATION";
    if let Some(path) = std::env::var_os(CHILD) {
        let root = PathBuf::from(path);
        let _lock = real_root(&root).await;
        let op = std::env::var(OP).unwrap();
        let _tree = jobs(&root, &op).await;
        fs::write(root.join("job-ready"), "").unwrap();
        std::future::pending::<()>().await;
        return;
    }
    let f = Case::new(&["api"]).await;
    let other = Case::new(&["api"]).await;
    let _other = real_root(&other.data).await;
    let sibling = id();
    // This also makes this test process the outer subreaper for the killed
    // Host's descendants. A distinct user systemd scope must remain live.
    let two = jobs(&other.data, &sibling).await;
    let op = id();
    let mut host = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "required::real_user_manager_detached_crash",
            "--ignored",
            "--nocapture",
        ])
        .env(CHILD, &f.data)
        .env(OP, &op)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    wait(|| f.data.join("job-ready").exists()).await;
    let pid = read_pid(&f.data.join(&op), "detached");
    let before = record(&f.data, &op);
    assert_eq!(before["empty"], false);
    host.kill().await.unwrap();
    assert_eq!(
        fs::read_to_string(format!("/proc/{pid}/cgroup"))
            .unwrap()
            .trim(),
        format!("0::{}", before["group"].as_str().unwrap())
    );
    assert_eq!(record(&f.data, &op), before);
    let _restart = real_root(&f.data).await;
    assert_drained(&f.data, &op);
    assert!(launch(&f.data, &op).is_err());
    assert_eq!(record(&other.data, &sibling)["empty"], false);
    let sibling_pid = read_pid(&other.data.join(&sibling), "detached");
    assert!(Path::new(&format!("/proc/{sibling_pid}")).exists());
    two.reap().await.unwrap();
    assert_drained(&other.data, &sibling);
}
