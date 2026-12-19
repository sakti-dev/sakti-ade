//! Host-private receipts. No process identifier on disk is ever a signal target.
//! The Host data lock excludes predecessors; leases also exclude recovery in
//! the same process. Required Worker failures hold their own receipt, not
//! a sibling. Loss of owner or inventory integrity blocks the whole root.
use super::{super::disk, adopted, systemd::Systemd};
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
    // Old receipt shape and legacy launch policy stay unchanged.
    #[serde(default, skip_serializing_if = "legacy")]
    required: bool,
    pub(crate) unit: String,
    pub(super) invocation: Option<String>,
    pub(super) group: Option<String>,
    empty: bool,
}

fn legacy(required: &bool) -> bool {
    !*required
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
    // The real manager also revalidates immediately before each kernel
    // action. Keep the single-transition seam for controlled peers.
    fn kill_checked(&self, r: &Receipt, check: &dyn Fn() -> io::Result<()>) -> io::Result<()> {
        check()?;
        self.kill(r)
    }
}

struct Backend {
    owner: String,
    manager: Option<Arc<dyn Manager>>,
    blocked: AtomicBool,
    held: Mutex<HashSet<String>>,
}

enum Slot {
    Recovering,
    Invalid,
    Ready(Arc<Backend>),
}

type Registry = HashMap<PathBuf, Slot>;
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

#[cfg(test)]
pub(crate) fn worker_scope_available(root: &Path) -> bool {
    ROOTS.lock().is_ok_and(|roots| {
        matches!(roots.get(root), Some(Slot::Ready(backend))
            if backend.manager.is_some() && !backend.blocked.load(Ordering::Acquire))
    })
}

pub(crate) fn recover(root: &Path, manager: Arc<dyn Manager>) -> io::Result<()> {
    select(root, manager, true)
}

// Do not hold the global registry lock over any systemd call. The per-root
// reservation rejects concurrent admission/recovery until inventory is stable.
fn select(root: &Path, manager: Arc<dyn Manager>, recover: bool) -> io::Result<()> {
    {
        let mut roots = ROOTS.lock().map_err(|_| uncertain())?;
        match roots.get(root) {
            Some(Slot::Recovering) => return Err(uncertain()),
            Some(Slot::Invalid) if !recover => return Err(uncertain()),
            Some(Slot::Ready(_)) if !recover => return Ok(()),
            Some(Slot::Ready(current)) if Arc::strong_count(current) != 1 => {
                return Err(uncertain());
            }
            _ => {}
        }
        roots.insert(root.to_owned(), Slot::Recovering);
    }
    let selected = initialize(root, manager, recover);
    let mut roots = ROOTS.lock().map_err(|_| uncertain())?;
    match selected {
        Ok(backend) => {
            roots.insert(root.to_owned(), Slot::Ready(Arc::new(backend)));
            Ok(())
        }
        Err(e) => {
            roots.insert(root.to_owned(), Slot::Invalid);
            required();
            Err(e)
        }
    }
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
    let mut held = HashSet::new();
    for receipt in pending {
        if let Err(error) = finish(root, &receipt, manager.as_ref(), None) {
            // A scoped Worker can remain held by worker_runs and its marker.
            // Preserve the stricter startup contract for pre-existing routes.
            if !receipt.required {
                return Err(error);
            }
            unchanged(root, &receipt)?;
            held.insert(receipt.launch);
            required();
        }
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
        held: Mutex::new(held),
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
    {
        let roots = ROOTS.lock().map_err(|_| uncertain())?;
        match roots.get(data_root) {
            Some(Slot::Ready(backend))
                if backend.owner == key && !backend.blocked.load(Ordering::Acquire) => {}
            Some(_) => return Err(uncertain()),
            None => {}
        }
    }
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
            Some(Slot::Ready(backend)) if backend.owner == key => {
                // The async Worker's final gate also reads failed receipts.
                // A held launch needs independent startup reconciliation;
                // never poll a failing manager again on that gate's thread.
                if r.required
                    && backend
                        .held
                        .lock()
                        .map_err(|_| uncertain())?
                        .contains(&r.launch)
                {
                    return Err(uncertain());
                }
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
    held: AtomicBool,
}

impl Scope {
    pub(super) fn cgroup(&self) -> Option<&str> {
        self.receipt.group.as_deref()
    }

    pub(super) fn begin(
        root: &Path,
        operation: Option<&str>,
        required: bool,
    ) -> io::Result<Option<Self>> {
        if operation.is_some_and(|op| !uuid(op)) {
            return Err(uncertain());
        }
        select(root, Arc::new(Systemd), false)?;
        let roots = ROOTS.lock().map_err(|_| uncertain())?;
        let Some(Slot::Ready(backend)) = roots.get(root) else {
            return Err(uncertain());
        };
        let backend = backend.clone();
        if backend.blocked.load(Ordering::Acquire)
            || !owner(root, false).is_ok_and(|key| key.as_ref() == Some(&backend.owner))
        {
            backend.blocked.store(true, Ordering::Release);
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
            required,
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
            held: AtomicBool::new(false),
        }))
    }

    fn manager(&self) -> io::Result<&dyn Manager> {
        self.backend.manager.as_deref().ok_or_else(uncertain)
    }

    fn unchanged(&self) -> io::Result<PathBuf> {
        if self.backend.blocked.load(Ordering::Acquire)
            || self.receipt.boot != boot()?
            || self.receipt.owner != self.backend.owner
        {
            return Err(uncertain());
        }
        unchanged(&self.root, &self.receipt)
            .inspect_err(|_| self.backend.blocked.store(true, Ordering::Release))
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
        if !live.populated || !self.receipt.matches(&live) || self.held.load(Ordering::Acquire) {
            return Err(uncertain());
        }
        self.unchanged()?;
        Ok(())
    }

    pub(super) fn block(&self) {
        self.held.store(true, Ordering::Release);
        if self.receipt.required {
            if let Ok(mut held) = self.backend.held.lock() {
                held.insert(self.receipt.launch.clone());
            } else {
                self.backend.blocked.store(true, Ordering::Release);
            }
        }
        // A failed manager call is not evidence that a different
        // operation's receipt or binding is bad.
        if unchanged(&self.root, &self.receipt).is_err() {
            self.backend.blocked.store(true, Ordering::Release);
        }
        required();
    }

    pub(super) fn close(self) -> io::Result<()> {
        finish(&self.root, &self.receipt, self.manager()?, None).inspect_err(|_| self.block())
    }

    pub(super) fn close_worker(self, mut wait: impl FnMut() -> io::Result<()>) -> io::Result<()> {
        finish(
            &self.root,
            &self.receipt,
            self.manager()?,
            Some((&mut wait, &self.held)),
        )
        .inspect_err(|_| self.block())
    }
}

fn unchanged(root: &Path, r: &Receipt) -> io::Result<PathBuf> {
    let path = r.file(&root.join("acp-scopes"));
    if owner(root, false)?.as_ref() != Some(&r.owner) || Receipt::load(&path, &r.owner)? != *r {
        return Err(uncertain());
    }
    Ok(path)
}

fn quiesce(root: &Path, r: &Receipt, manager: &dyn Manager) -> io::Result<()> {
    unchanged(root, r)?;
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
            manager.kill_checked(r, &|| {
                unchanged(root, r)?;
                if r.boot != boot()? {
                    return Err(uncertain());
                }
                Ok(())
            })?;
            signalled = true;
        }
        thread::sleep(Duration::from_millis(15));
    }
    Ok(())
}

type DirectWait<'a> = (&'a mut dyn FnMut() -> io::Result<()>, &'a AtomicBool);

fn finish(
    root: &Path,
    r: &Receipt,
    manager: &dyn Manager,
    direct: Option<DirectWait<'_>>,
) -> io::Result<()> {
    let recovery = direct.is_none();
    let same_boot = boot().map(|current| current == r.boot);
    let drained = match same_boot {
        Ok(true) => quiesce(root, r, manager),
        Ok(false) if recovery => Ok(()),
        _ => Err(uncertain()),
    };
    // Even a failed observation cannot abandon our owned direct child.
    let held = if let Some((wait, held)) = direct {
        wait()?;
        held.load(Ordering::Acquire)
    } else {
        false
    };
    drained?;
    if r.required && r.boot == boot()? {
        unchanged(root, r)?;
        if let Some(group) = &r.group {
            adopted::drain(group, recovery)?;
        }
        // No retry of a destructive action. A changed binding, renewed
        // population or loss of the manager after the wait is not proof.
        if manager
            .inspect(r, None)?
            .is_some_and(|live| !r.matches(&live) || live.populated)
        {
            return Err(uncertain());
        }
    }
    if held {
        // A failed live verification can be resolved only by independent
        // admission-time recovery, not by this same operation's finalizer.
        return Err(uncertain());
    }
    let path = unchanged(root, r)?;
    if r.operation.is_some() {
        let mut proof = r.clone();
        proof.empty = true;
        disk::json(&path, &proof)
    } else {
        fs::remove_file(&path)?;
        fs::File::open(root.join("acp-scopes"))?.sync_all()
    }
}
