//! Host-private receipts. No process identifier on disk is ever a signal target.
//! The Host data lock excludes predecessors; leases also exclude recovery in
//! the same process. A failed admission poisons this root until reconciliation.
use super::{super::disk, systemd::Systemd};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

pub(super) fn uncertain() -> io::Error {
    io::Error::other("scope ownership or emptiness unverified")
}

fn uuid(value: &str) -> bool {
    Uuid::parse_str(value).is_ok_and(|u| {
        u.get_version_num() == 4
            && u.get_variant() == uuid::Variant::RFC4122
            && u.to_string() == value
    })
}

fn boot() -> io::Result<String> {
    let id = fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    let id = id.trim();
    if !uuid(id) {
        return Err(uncertain());
    }
    Ok(id.into())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Owner {
    key: String,
    dev: u64,
    ino: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Receipt {
    owner: String,
    boot: String,
    launch: String,
    operation: Option<String>,
    pub(crate) unit: String,
    pub(super) invocation: Option<String>,
    pub(super) group: Option<String>,
    empty: bool,
}

impl Receipt {
    fn name(owner: &str, launch: &str) -> String {
        format!("sakti-{owner}-{launch}.scope")
    }

    pub(crate) fn slice(&self) -> String {
        format!("sakti{}.slice", self.owner.replace('-', ""))
    }

    fn file(&self, dir: &Path) -> PathBuf {
        match &self.operation {
            Some(op) => dir.join(format!("worker-{op}.json")),
            None => dir.join(format!("launch-{}.json", self.launch)),
        }
    }

    pub(super) fn matches(&self, live: &Live) -> bool {
        self.invocation.as_ref() == Some(&live.invocation)
            && self.group.as_ref() == Some(&live.group)
    }

    fn valid_binding(&self) -> bool {
        match (&self.invocation, &self.group) {
            (None, None) => true,
            (Some(inv), Some(group)) => {
                inv.len() == 32
                    && inv.bytes().all(|c| c.is_ascii_hexdigit())
                    && inv.bytes().any(|c| c != b'0')
                    && group.starts_with('/')
                    && !group.contains("..")
                    && !group.contains("//")
                    && group.ends_with(&format!("/{}/{}", self.slice(), self.unit))
            }
            _ => false,
        }
    }

    fn load(path: &Path, owner: &str) -> io::Result<Self> {
        let r: Self = private(path)?;
        if r.owner != owner
            || !uuid(&r.boot)
            || !uuid(&r.launch)
            || r.operation.as_deref().is_some_and(|v| !uuid(v))
            || r.unit != Self::name(owner, &r.launch)
            || r.file(path.parent().ok_or_else(uncertain)?) != path
            || !r.valid_binding()
        {
            return Err(uncertain());
        }
        if r.operation.is_some() {
            // A separate immutable launch marker prevents a lost mutable
            // receipt from being mistaken for a legacy, PGID-only operation.
            let marker = path.with_extension("launch");
            match fs::symlink_metadata(&marker) {
                Ok(_) if private::<String>(&marker)? == r.launch => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound && r.invocation.is_none() => {
                    // Crash during reservation, before admission could start.
                }
                _ => return Err(uncertain()),
            }
        }
        Ok(r)
    }
}

fn secure(meta: &fs::Metadata) -> bool {
    // SAFETY: read-only effective user lookup.
    meta.uid() == unsafe { libc::geteuid() } && meta.mode() & 0o077 == 0
}

fn private<T: DeserializeOwned>(path: &Path) -> io::Result<T> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.nlink() != 1 || !secure(&meta) {
        return Err(uncertain());
    }
    disk::read(path, 4096)
}

fn owner(root: &Path, create: bool) -> io::Result<Option<String>> {
    let dir = root.join("acp-scopes");
    let meta = fs::metadata(root)?;
    if root.canonicalize()? != root {
        return Err(uncertain());
    }
    let path = dir.join("owner");
    match fs::symlink_metadata(&dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if !create {
                return Ok(None);
            }
            disk::directory(&dir)?;
            fs::File::open(root)?.sync_all()?;
        }
        Ok(m) if m.is_dir() && secure(&m) => {}
        _ => return Err(uncertain()),
    }
    if create && !path.try_exists()? {
        // A crash while creating the owner can leave only an atomic-write scratch file.
        for entry in fs::read_dir(&dir)? {
            if !scratch(&entry?.file_name().to_string_lossy()) {
                return Err(uncertain());
            }
        }
        let identity = Owner {
            key: Uuid::new_v4().to_string(),
            dev: meta.dev(),
            ino: meta.ino(),
        };
        disk::json(&path, &identity)?;
    }
    let identity: Owner = private(&path)?;
    if !uuid(&identity.key) || identity.dev != meta.dev() || identity.ino != meta.ino() {
        return Err(uncertain());
    }
    Ok(Some(identity.key))
}

fn scratch(name: &str) -> bool {
    name.strip_prefix('.')
        .and_then(|v| v.strip_suffix(".tmp"))
        .is_some_and(uuid)
}

#[derive(Clone)]
pub(crate) struct Live {
    pub(crate) invocation: String,
    pub(crate) group: String,
    pub(crate) populated: bool,
}

pub(crate) trait Manager: Send + Sync {
    fn available(&self) -> bool;
    fn start(&self, r: &Receipt, pid: u32) -> io::Result<()>;
    // None means successful exact-name absence. With pid, require actual membership.
    fn inspect(&self, r: &Receipt, pid: Option<u32>) -> io::Result<Option<Live>>;
    fn kill(&self, r: &Receipt) -> io::Result<()>;
}

struct Backend {
    owner: String,
    manager: Option<Arc<dyn Manager>>,
    blocked: AtomicBool,
}

type Registry = HashMap<PathBuf, Option<Arc<Backend>>>;
static ROOTS: LazyLock<Mutex<Registry>> = LazyLock::new(Default::default);

fn required() {
    tracing::error!(
        event = "worker_containment_recovery_required",
        backend = "systemd"
    );
}

pub(crate) fn recover_owned_scopes(data_root: &Path) -> io::Result<()> {
    recover(data_root, Arc::new(Systemd))
}

pub(crate) fn worker_scope_available(root: &Path) -> bool {
    ROOTS.lock().is_ok_and(|roots| {
        roots
            .get(root)
            .and_then(Option::as_deref)
            .is_some_and(|backend| {
                backend.manager.is_some() && !backend.blocked.load(Ordering::Acquire)
            })
    })
}

pub(crate) fn recover(root: &Path, manager: Arc<dyn Manager>) -> io::Result<()> {
    let mut roots = ROOTS.lock().map_err(|_| uncertain())?;
    if let Some(Some(current)) = roots.get(root)
        && Arc::strong_count(current) != 1
    {
        return Err(uncertain());
    }
    roots.insert(root.to_owned(), None);
    let selected = initialize(root, manager, true).inspect_err(|_| required())?;
    roots.insert(root.to_owned(), Some(Arc::new(selected)));
    Ok(())
}

fn initialize(root: &Path, manager: Arc<dyn Manager>, recover: bool) -> io::Result<Backend> {
    let key = owner(root, true)?.ok_or_else(uncertain)?;
    let dir = root.join("acp-scopes");
    // Validate a stable inventory before atomic proof renames or unlinking
    // any non-Worker launch. Do not mutate a directory while enumerating it.
    let mut launches = HashSet::new();
    let mut pending = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let file = entry?;
        if file.file_name() == "owner" || scratch(&file.file_name().to_string_lossy()) {
            continue;
        }
        if file.file_name().to_string_lossy().starts_with("worker-")
            && file.path().extension().is_some_and(|v| v == "launch")
        {
            Receipt::load(&file.path().with_extension("json"), &key)?;
            continue;
        }
        let receipt = Receipt::load(&file.path(), &key)?;
        if !launches.insert(receipt.launch.clone()) {
            return Err(uncertain());
        }
        if !receipt.empty {
            // Lazy construction (standalone ports) must never reap a predecessor.
            if !recover {
                return Err(uncertain());
            }
            pending.push(receipt);
        }
    }
    for receipt in pending {
        finish(root, &receipt, manager.as_ref())?;
    }
    let manager = if manager.available() && boot().is_ok() {
        tracing::info!(event = "worker_containment_enabled", backend = "systemd");
        Some(manager)
    } else {
        tracing::info!(
            event = "worker_containment_fallback",
            backend = "process_group"
        );
        None
    };
    Ok(Backend {
        owner: key,
        manager,
        blocked: AtomicBool::new(false),
    })
}

/// Read-only; run outside Worker database transactions. Never ask
/// systemd to mutate anything here, and never infer cleanup from an old PGID.
pub(crate) fn worker_scope_proven_empty(
    data_root: &Path,
    operation_id: &str,
) -> io::Result<Option<bool>> {
    if !uuid(operation_id) {
        return Err(uncertain());
    }
    let Some(key) = owner(data_root, false)? else {
        if ROOTS
            .lock()
            .map_err(|_| uncertain())?
            .contains_key(data_root)
        {
            return Err(uncertain());
        }
        return Ok(None);
    };
    let path = data_root
        .join("acp-scopes")
        .join(format!("worker-{operation_id}.json"));
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return match fs::symlink_metadata(path.with_extension("launch")) {
                Err(missing) if missing.kind() == io::ErrorKind::NotFound => Ok(None),
                _ => Err(uncertain()),
            };
        }
        Err(e) => return Err(e),
        Ok(_) => {}
    }
    let r = Receipt::load(&path, &key)?;
    if r.empty || r.boot != boot()? {
        return Ok(Some(true));
    }
    if r.invocation.is_none() {
        return Err(uncertain());
    }
    // An unreconciled bound receipt never authorizes release. Disappearance
    // must be reconciled under the Host lock, even if a query races teardown.
    let manager = {
        let roots = ROOTS.lock().map_err(|_| uncertain())?;
        match roots.get(data_root) {
            Some(Some(backend)) if backend.owner == key => {
                backend.manager.clone().ok_or_else(uncertain)?
            }
            Some(_) => return Err(uncertain()),
            None => Arc::new(Systemd) as Arc<dyn Manager>,
        }
    };
    match manager.inspect(&r, None)? {
        Some(live) if live.populated && r.matches(&live) => Ok(Some(false)),
        _ => Err(uncertain()),
    }
}

pub(super) struct Scope {
    root: PathBuf,
    backend: Arc<Backend>,
    receipt: Receipt,
}

impl Scope {
    pub(super) fn begin(root: &Path, operation: Option<&str>) -> io::Result<Option<Self>> {
        let mut roots = ROOTS.lock().map_err(|_| uncertain())?;
        if !roots.contains_key(root) {
            let selected = initialize(root, Arc::new(Systemd), false)?;
            roots.insert(root.to_owned(), Some(Arc::new(selected)));
        }
        let backend = roots.get(root).cloned().flatten().ok_or_else(uncertain)?;
        if backend.blocked.load(Ordering::Acquire)
            || owner(root, false)?.as_ref() != Some(&backend.owner)
            || operation.is_some_and(|op| !uuid(op))
        {
            return Err(uncertain());
        }
        if let Some(operation) = operation {
            let file = root
                .join("acp-scopes")
                .join(format!("worker-{operation}.json"));
            for path in [file.with_extension("launch"), file] {
                match fs::symlink_metadata(path) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    _ => return Err(uncertain()),
                }
            }
        }
        if backend.manager.is_none() {
            return Ok(None);
        }
        let launch = Uuid::new_v4().to_string();
        let receipt = Receipt {
            unit: Receipt::name(&backend.owner, &launch),
            owner: backend.owner.clone(),
            boot: boot()?,
            launch,
            operation: operation.map(str::to_owned),
            invocation: None,
            group: None,
            empty: false,
        };
        let path = receipt.file(&root.join("acp-scopes"));
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            _ => return Err(uncertain()),
        }
        disk::json(&path, &receipt)?;
        if receipt.operation.is_some() {
            disk::json(&path.with_extension("launch"), &receipt.launch)?;
        }
        Ok(Some(Self {
            root: root.to_owned(),
            backend,
            receipt,
        }))
    }

    fn manager(&self) -> io::Result<&dyn Manager> {
        self.backend.manager.as_deref().ok_or_else(uncertain)
    }

    fn unchanged(&self) -> io::Result<PathBuf> {
        let path = self.receipt.file(&self.root.join("acp-scopes"));
        if self.backend.blocked.load(Ordering::Acquire)
            || owner(&self.root, false)?.as_ref() != Some(&self.backend.owner)
            || Receipt::load(&path, &self.backend.owner)? != self.receipt
            || self.receipt.boot != boot()?
        {
            return Err(uncertain());
        }
        Ok(path)
    }

    pub(super) fn admit(&mut self, pid: u32) -> io::Result<()> {
        let path = self.unchanged()?;
        self.manager()?.start(&self.receipt, pid)?;
        let live = self
            .manager()?
            .inspect(&self.receipt, Some(pid))?
            .ok_or_else(uncertain)?;
        let mut bound = self.receipt.clone();
        bound.invocation = Some(live.invocation);
        bound.group = Some(live.group);
        if !live.populated || !bound.valid_binding() {
            return Err(uncertain());
        }
        self.unchanged()?;
        disk::json(&path, &bound)?;
        self.receipt = bound;
        self.verify(pid)
    }

    pub(super) fn verify(&self, pid: u32) -> io::Result<()> {
        self.unchanged()?;
        let live = self
            .manager()?
            .inspect(&self.receipt, Some(pid))?
            .ok_or_else(uncertain)?;
        if !live.populated || !self.receipt.matches(&live) {
            return Err(uncertain());
        }
        Ok(())
    }

    pub(super) fn block(&self) {
        self.backend.blocked.store(true, Ordering::Release);
        required();
    }

    pub(super) fn close(self) -> io::Result<()> {
        finish(&self.root, &self.receipt, self.manager()?).inspect_err(|_| self.block())
    }
}

fn finish(root: &Path, r: &Receipt, manager: &dyn Manager) -> io::Result<()> {
    let dir = root.join("acp-scopes");
    let path = r.file(&dir);
    let unchanged = || {
        if owner(root, false)?.as_ref() != Some(&r.owner) || Receipt::load(&path, &r.owner)? != *r {
            Err(uncertain())
        } else {
            Ok(())
        }
    };
    unchanged()?;
    if r.boot == boot()? {
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut signalled = false;
        while let Some(live) = manager.inspect(r, None)? {
            if !r.matches(&live) {
                // Includes a present but never-bound gate. It must expire on
                // parent loss; neither a unit name nor a PID permits a stop.
                return Err(uncertain());
            }
            if !live.populated {
                break;
            }
            if Instant::now() >= deadline {
                return Err(uncertain());
            }
            if !signalled {
                unchanged()?;
                manager.kill(r)?;
                signalled = true;
            }
            thread::sleep(Duration::from_millis(15));
        }
    }
    unchanged()?;
    if r.operation.is_some() {
        let mut proof = r.clone();
        proof.empty = true;
        disk::json(&path, &proof)
    } else {
        fs::remove_file(&path)?;
        fs::File::open(dir)?.sync_all()
    }
}
