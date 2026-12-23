//! Blocking, private Bash spools. SQLite serializes admission/eviction; the file
//! lock follows the open description (including duplicates passed as pipe stdin).
use super::super::{
    Policy,
    activity::{Scope, now},
};
use super::{artifact_dir, queries};
use reylo::sqlx::{self, SqliteConnection};
use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::{
        fd::AsRawFd,
        unix::{
            ffi::{OsStrExt, OsStringExt},
            fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
        },
    },
    path::{Component, Path, PathBuf},
    sync::{OnceLock, mpsc},
};
const CAP: usize = 2 * 1024 * 1024;
// Reserve a whole slot, even for an empty file or an active writer. At most
// 64 MiB of retained bodies and 32 command receipts; no unbounded empty logs.
const SLOTS: usize = 32;
const ID_PREFIX: &str = "run-";
const ID_CHARS: [char; 32] = [
    '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'j',
    'k', 'm', 'n', 'p', 'q', 'r', 's', 't', 'v', 'w', 'x', 'y', 'z',
];
const ID_SUFFIX_LEN: usize = 12;
pub(crate) const ID_LEN: usize = ID_PREFIX.len() + ID_SUFFIX_LEN;
const UNAVAILABLE: &str = "Bash output unavailable";
#[cfg(test)]
const DDL: &str = include_str!("../../../../tests/fixtures/schema/codemode-bash-output.sql");
#[cfg(test)]
const RECEIPT: &str = queries::get_bash_output::SQL;

fn unavailable(_: impl std::fmt::Display) -> String {
    UNAVAILABLE.into()
}
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, UNAVAILABLE)
}

#[derive(Clone)]
pub(crate) struct Owner {
    pub scope: Scope,
    pub conversation_id: String,
    pub turn_id: String,
    pub script_id: String,
    pub ordinal: u32,
    pub project_id: String,
    pub worktree_root: PathBuf,
    pub cwd: PathBuf,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Completed,
    Interrupted,
    TimedOut,
}

impl Status {
    fn key(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Interrupted => "interrupted",
            Self::TimedOut => "timed_out",
        }
    }
    fn parse(s: &str) -> Result<Self, String> {
        match s {
            "completed" => Ok(Self::Completed),
            "interrupted" => Ok(Self::Interrupted),
            "timed_out" => Ok(Self::TimedOut),
            _ => Err(UNAVAILABLE.into()),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Log {
    pub id: String,
    pub owner: Owner,
    pub command: String,
    pub status: Status,
    pub exit_code: Option<i32>,
    pub truncated: bool,
    dirs: Dirs,
}

// Device + inode, also birth time where the filesystem exposes it. Unlike ctime,
// birth time doesn't change when a command adds/removes files inside a directory.
fn identity(f: &File) -> io::Result<Vec<u8>> {
    let m = f.metadata()?;
    let mut id = [m.dev().to_le_bytes(), m.ino().to_le_bytes()].concat();
    if let Ok(when) = m.created()
        && let Ok(t) = when.duration_since(std::time::UNIX_EPOCH)
    {
        id.extend_from_slice(&t.as_secs().to_le_bytes());
        id.extend_from_slice(&t.subsec_nanos().to_le_bytes());
    }
    Ok(id)
}

#[derive(Clone)]
struct Dirs(Vec<u8>, Vec<u8>);

fn proc_fd(f: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", f.as_raw_fd()))
}

// Walk ordinary components only, relative to a pinned parent. Do not follow
// symlinks in either the stored worktree root or the cwd below it.
fn directory(mut base: File, path: &Path) -> io::Result<File> {
    for part in path.components() {
        let Component::Normal(name) = part else {
            return Err(invalid());
        };
        base = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_PATH)
            .open(proc_fd(&base).join(name))?;
    }
    Ok(base)
}
impl Dirs {
    fn at(owner: &Owner) -> io::Result<Self> {
        let root = owner
            .worktree_root
            .strip_prefix("/")
            .map_err(|_| invalid())?;
        let rel = owner
            .cwd
            .strip_prefix(&owner.worktree_root)
            .map_err(|_| invalid())?;
        let root = directory(File::open("/")?, root)?;
        let cwd = directory(root.try_clone()?, rel)?;
        Ok(Self(identity(&root)?, identity(&cwd)?))
    }
}
impl Log {
    /// For the dispatcher's final check on its *opened* grant handles.
    pub(crate) fn matches_dirs(&self, worktree: &File, cwd: &File) -> bool {
        identity(worktree).is_ok_and(|id| id == self.dirs.0)
            && identity(cwd).is_ok_and(|id| id == self.dirs.1)
    }
}
pub(crate) fn id_pattern() -> String {
    let alphabet: String = ID_CHARS.iter().collect();
    format!("^{ID_PREFIX}[{alphabet}]{{{ID_SUFFIX_LEN}}}$")
}

pub(crate) fn valid_id(id: &str) -> bool {
    id.strip_prefix(ID_PREFIX).is_some_and(|suffix| {
        suffix.len() == ID_SUFFIX_LEN && suffix.chars().all(|c| ID_CHARS.contains(&c))
    })
}

fn new_id() -> String {
    format!("{ID_PREFIX}{}", nanoid::nanoid!(ID_SUFFIX_LEN, &ID_CHARS))
}

fn filename(id: &str) -> String {
    format!("{id}.bashlog")
}

// Open a harmless O_PATH first, verify the pinned inode, then reopen that exact
// object read-only. Never open a device/FIFO or follow a replacement symlink.
fn spool(dir: &File, at: &Path, id: &str) -> io::Result<File> {
    if !valid_id(id) {
        return Err(invalid());
    }
    open_spool(dir, &at.join(filename(id)))
}

fn open_spool(dir: &File, path: &Path) -> io::Result<File> {
    let pin = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
        .open(path)?;
    let m = pin.metadata()?;
    if !m.is_file() || m.nlink() != 1 || m.uid() != dir.metadata()?.uid() || m.mode() & 0o077 != 0 {
        return Err(invalid());
    }
    File::open(proc_fd(&pin))
}

// A shared lock is the retained reader's lease. Never block on another lease
// while SQLite is locked; skip leased candidates or refuse admission instead.
fn lock(file: &File, exclusive: bool) -> io::Result<bool> {
    let op = if exclusive {
        libc::LOCK_EX
    } else {
        libc::LOCK_SH
    };
    // SAFETY: the borrowed file descriptor stays open for the duration of flock.
    if unsafe { libc::flock(file.as_raw_fd(), op | libc::LOCK_NB) } == 0 {
        return Ok(true);
    }
    let err = io::Error::last_os_error();
    if err.kind() == io::ErrorKind::WouldBlock {
        Ok(false)
    } else {
        Err(err)
    }
}

fn unlock(file: &File) -> io::Result<()> {
    // SAFETY: the borrowed file descriptor stays open for the duration of flock.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

type ReceiptJob = Box<dyn FnOnce(&tokio::runtime::Runtime) + Send>;

// Spool admission and Drop both require a synchronous receipt acknowledgement.
// Keep the SQLx runtime independent of the async callers that wait for it.
fn receipt_task<T: Send + 'static>(
    task: impl Future<Output = Result<T, String>> + Send + 'static,
) -> Result<T, String> {
    static SENDER: OnceLock<Result<mpsc::Sender<ReceiptJob>, String>> = OnceLock::new();
    let sender = SENDER
        .get_or_init(|| {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(unavailable)?;
            let (sender, jobs) = mpsc::channel::<ReceiptJob>();
            std::thread::Builder::new()
                .name("bash-output-receipts".into())
                .spawn(move || {
                    for job in jobs {
                        job(&runtime);
                    }
                })
                .map_err(unavailable)?;
            Ok(sender)
        })
        .as_ref()
        .map_err(|error| error.clone())?;
    let (reply, result) = mpsc::sync_channel(1);
    sender
        .send(Box::new(move |runtime| {
            let _ = reply.send(runtime.block_on(task));
        }))
        .map_err(unavailable)?;
    result.recv().map_err(unavailable)?
}

fn encoded_integer(value: u64) -> sqlx::Result<i64> {
    i64::try_from(value).map_err(|error| sqlx::Error::Encode(Box::new(error)))
}

// Under IMMEDIATE admission, remove the body before deleting its receipt. A
// crash can leave a missing body but never an unaccounted large body.
async fn evict(db: &mut SqliteConnection, dir: &File, at: &Path) -> sqlx::Result<()> {
    let rows = queries::list_evictable_bash_outputs::Query
        .run(&mut *db)
        .await?;
    for row in rows {
        match spool(dir, at, &row.id) {
            Ok(file) => {
                if !lock(&file, true)? {
                    continue;
                }
                if identity(&file)? != row.file_identity {
                    return Err(invalid().into());
                }
                fs::remove_file(at.join(filename(&row.id)))?;
                dir.sync_all()?;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        queries::remove_bash_output::Query { id: &row.id }
            .run(db)
            .await?;
        return Ok(());
    }
    Err(
        io::Error::other("Bash output storage busy; retry after active commands or readers finish")
            .into(),
    )
}

struct UncommittedSpool {
    directory: File,
    path: Option<PathBuf>,
}

impl Drop for UncommittedSpool {
    fn drop(&mut self) {
        if let Some(path) = &self.path {
            let _ = fs::remove_file(path);
        }
    }
}

async fn allocate(root: PathBuf, owner: Owner, command: String) -> Result<(File, Log), String> {
    let dirs = Dirs::at(&owner).map_err(unavailable)?;
    // Never create private state inside a caller's checkout.
    let home = fs::canonicalize(&root).map_err(unavailable)?;
    if home.starts_with(&owner.worktree_root)
        || owner
            .worktree_root
            .starts_with(home.join("codemode-artifacts"))
    {
        return Err(UNAVAILABLE.into());
    }
    let database = root.join("host.sqlite3");
    let (id, file, mut spool) = super::super::write_sqlite(&database, Policy::Worker, async |db| {
        let (dir, at) = artifact_dir(&root, true)?;
        // Reserve the call key before pruning so duplicates cannot evict another log.
        for _ in 0..8 {
            let id = new_id();
            let inserted = queries::reserve_bash_output::Query {
                id: &id,
                scope: owner.scope.key(),
                conversation_id: &owner.conversation_id,
                turn_id: &owner.turn_id,
                script_id: &owner.script_id,
                ordinal: i64::from(owner.ordinal),
                project_id: &owner.project_id,
                root_path: owner.worktree_root.as_os_str().as_bytes().to_vec(),
                cwd_path: owner.cwd.as_os_str().as_bytes().to_vec(),
                root_identity: dirs.0.clone(),
                cwd_identity: dirs.1.clone(),
                command: &command,
                started_ms: encoded_integer(now())?,
            }
            .run(&mut *db)
            .await?;
            if inserted == 0 {
                continue;
            }
            let path = at.join(filename(&id));
            let file = match OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&path)
            {
                Ok(file) => file,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    queries::remove_bash_output::Query { id: &id }
                        .run(&mut *db)
                        .await?;
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            let spool = UncommittedSpool {
                directory: dir,
                path: Some(path),
            };
            if !lock(&file, true)? {
                return Err(invalid().into());
            }
            spool.directory.sync_all()?;
            File::open(proc_fd(&spool.directory).join(".."))?.sync_all()?;
            queries::identify_bash_output::Query {
                id: &id,
                file_identity: identity(&file)?,
            }
            .run(&mut *db)
            .await?;
            let total = queries::count_bash_outputs::Query
                .run(&mut *db)
                .await?
                .total;
            if total > SLOTS as i64 {
                evict(db, &spool.directory, &at).await?;
            }
            return Ok((id, file, spool));
        }
        Err(invalid().into())
    })
    .await
    .map_err(unavailable)?;
    spool.path = None;
    Ok((
        file,
        Log {
            id,
            owner,
            command,
            dirs,
            status: Status::Interrupted,
            exit_code: None,
            truncated: false,
        },
    ))
}

pub(crate) struct Writer {
    root: PathBuf,
    file: File,
    log: Log,
    bytes: usize,
    settled: bool,
    faulted: bool,
}
impl Writer {
    pub(crate) async fn attach(&self, root: &Path) -> reylo::sqlx::Result<bool> {
        let owner = &self.log.owner;
        let mut db =
            super::super::connect_sqlite(&root.join("host.sqlite3"), Policy::Worker).await?;
        let preview = format!("Output ID: {}", self.log.id);
        Ok(queries::attach_bash_receipt::Query {
            scope: owner.scope.key(),
            turn_id: &owner.turn_id,
            ordinal: i64::from(owner.ordinal),
            script_id: &owner.script_id,
            conversation_id: &owner.conversation_id,
            preview: Some(&preview),
        }
        .run(&mut db)
        .await?
            == 1)
    }

    pub(crate) fn start(root: &Path, owner: Owner, command: &str) -> Result<Self, String> {
        if command.trim().is_empty()
            || command.len() > 16384
            || owner.ordinal == 0
            || [
                &owner.project_id,
                &owner.turn_id,
                &owner.script_id,
                &owner.conversation_id,
            ]
            .iter()
            .any(|s| s.is_empty() || s.len() > 4096)
        {
            return Err(UNAVAILABLE.into());
        }
        let root = root.to_owned();
        let (file, log) = receipt_task(allocate(root.clone(), owner, command.to_owned()))?;
        Ok(Self {
            root,
            file,
            log,
            bytes: 0,
            settled: false,
            faulted: false,
        })
    }
    pub(crate) fn id(&self) -> &str {
        &self.log.id
    }
    pub(crate) fn matches_dirs(&self, worktree: &File, cwd: &File) -> bool {
        self.log.matches_dirs(worktree, cwd)
    }
    /// The capture layer saw a missing tail (e.g. read error); the original
    /// process outcome and any subsequent recoverable bytes are independent.
    pub(crate) fn mark_incomplete(&mut self) {
        self.log.truncated = true;
    }

    pub(crate) fn append(&mut self, bytes: &[u8]) -> Result<(), String> {
        if self.faulted {
            return Err(UNAVAILABLE.into());
        }
        let count = bytes.len().min(CAP.saturating_sub(self.bytes));
        if let Err(e) = self.file.write_all(&bytes[..count]) {
            self.faulted = true;
            self.log.truncated = true;
            return Err(unavailable(e));
        }
        self.bytes += count;
        self.log.truncated |= count != bytes.len();
        Ok(())
    }
    fn settle(&mut self, status: Status, exit: Option<i32>) -> Result<(), String> {
        self.file
            .set_permissions(fs::Permissions::from_mode(0o400))
            .map_err(unavailable)?;
        self.file.sync_all().map_err(unavailable)?;
        let bytes = self.file.metadata().map_err(unavailable)?.len();
        if bytes > CAP as u64 {
            return Err(UNAVAILABLE.into());
        }
        let database = self.root.join("host.sqlite3");
        let id = self.log.id.clone();
        let truncated = self.log.truncated;
        let n = receipt_task(async move {
            let mut db = super::super::connect_sqlite(&database, Policy::Worker)
                .await
                .map_err(unavailable)?;
            queries::settle_bash_output::Query {
                id: &id,
                state: status.key(),
                exit_code: exit.map(i64::from),
                total_bytes: encoded_integer(bytes).map_err(unavailable)?,
                truncated: i64::from(truncated),
                ended_ms: encoded_integer(now()).map_err(unavailable)?,
            }
            .run(&mut db)
            .await
            .map_err(unavailable)
        })?;
        if n != 1 {
            return Err(UNAVAILABLE.into());
        }
        // Release LOCK_EX on the open file description now that the row is terminal;
        // a concurrent fork()/pre_exec may briefly hold an O_CLOEXEC duplicate.
        let _ = unlock(&self.file);
        self.log.status = status;
        self.log.exit_code = exit;
        Ok(())
    }
    pub(crate) fn finish(mut self, status: Status, exit_code: Option<i32>) -> Result<Log, String> {
        self.settled = true;
        self.settle(status, exit_code)?;
        Ok(self.log.clone())
    }
}
impl Drop for Writer {
    fn drop(&mut self) {
        if !self.settled {
            self.log.truncated = true;
            let _ = self.settle(Status::Interrupted, None);
        }
    }
}

pub(crate) async fn read_saved(
    root: &Path,
    scope: Scope,
    conversation_id: &str,
    id: &str,
) -> Result<Option<(Log, File)>, String> {
    if !valid_id(id) || conversation_id.is_empty() {
        return Ok(None);
    }
    let mut db = super::super::connect_sqlite(&root.join("host.sqlite3"), Policy::Observation)
        .await
        .map_err(unavailable)?;
    let Some(row) = (queries::get_bash_output::Query {
        scope: scope.key(),
        conversation_id,
        id,
    })
    .run(&mut db)
    .await
    .map_err(unavailable)?
    else {
        return Ok(None);
    };
    let log = Log {
        id: id.to_owned(),
        owner: Owner {
            scope,
            conversation_id: row.conversation_id,
            turn_id: row.turn_id,
            script_id: row.script_id,
            ordinal: u32::try_from(row.ordinal).map_err(unavailable)?,
            project_id: row.project_id,
            worktree_root: PathBuf::from(OsString::from_vec(row.root_path)),
            cwd: PathBuf::from(OsString::from_vec(row.cwd_path)),
        },
        dirs: Dirs(row.root_identity, row.cwd_identity),
        command: row.command,
        status: Status::parse(&row.state)?,
        exit_code: row
            .exit_code
            .map(i32::try_from)
            .transpose()
            .map_err(unavailable)?,
        truncated: row.truncated != 0,
    };
    let bytes = u64::try_from(row.total_bytes).map_err(unavailable)?;
    let root = root.to_owned();
    drop(db);
    tokio::task::spawn_blocking(move || checked_file(&root, log, &row.file_identity, bytes))
        .await
        .map_err(unavailable)?
}

fn checked_file(
    root: &Path,
    log: Log,
    file_id: &[u8],
    bytes: u64,
) -> Result<Option<(Log, File)>, String> {
    let Ok(dirs) = Dirs::at(&log.owner) else {
        return Ok(None);
    };
    if dirs.0 != log.dirs.0 || dirs.1 != log.dirs.1 {
        return Ok(None);
    }
    let (dir, at) = artifact_dir(root, false).map_err(unavailable)?;
    let file = match spool(&dir, &at, &log.id) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(unavailable(e)),
    };
    if !lock(&file, false).map_err(unavailable)? {
        return Ok(None);
    }
    // Eviction could have won the race between SELECT and flock; test nlink after locking.
    let m = file.metadata().map_err(unavailable)?;
    if m.nlink() != 1
        || m.len() != bytes
        || bytes > CAP as u64
        || identity(&file).map_err(unavailable)? != file_id
    {
        return Ok(None);
    }
    Ok(Some((log, file)))
}

#[cfg(test)]
pub(super) async fn install_sqlx(db: &mut SqliteConnection) -> sqlx::Result<()> {
    sqlx::raw_sql(DDL).execute(&mut *db).await?;
    sqlx::query(sqlx::AssertSqlSafe(format!("{RECEIPT} LIMIT 0")))
        .fetch_optional(&mut *db)
        .await?;
    let sql: String = sqlx::query_scalar(
        "SELECT sql FROM sqlite_schema WHERE type='table' AND name='codemode_bash_output'",
    )
    .fetch_one(&mut *db)
    .await?;
    fn body(sql: &str) -> Option<&str> {
        sql.split_once('(')
            .map(|(_, body)| body.trim_end().trim_end_matches(';'))
    }
    if body(DDL) != body(&sql) {
        return Err(sqlx::Error::Protocol(
            "Incompatible codemode_bash_output schema".into(),
        ));
    }
    let name: Vec<u8> =
        sqlx::query_scalar("SELECT CAST(file AS BLOB) FROM pragma_database_list WHERE name='main'")
            .fetch_one(&mut *db)
            .await?;
    use std::os::unix::ffi::OsStrExt;
    let db_path = std::path::Path::new(std::ffi::OsStr::from_bytes(&name));
    if db_path.file_name().is_none_or(|n| n != "host.sqlite3") {
        return Ok(());
    }
    let root = db_path
        .parent()
        .ok_or_else(|| sqlx::Error::Protocol("Missing database parent".into()))?;
    recover(db, root).await
}

struct RecoveryReceipt {
    id: String,
    state: String,
    file_identity: Vec<u8>,
}

enum RecoveryAction {
    Delete(String),
    Interrupt { id: String, len: i64, ended_ms: i64 },
}

/// Reconcile the private spool namespace before committing the matching receipt changes.
/// The caller holds the Host lock and the SQLite write transaction throughout.
pub(crate) async fn recover(db: &mut SqliteConnection, root: &Path) -> sqlx::Result<()> {
    let stored = queries::list_bash_receipts::Query
        .run(&mut *db)
        .await?
        .into_iter()
        .map(|row| RecoveryReceipt {
            id: row.id,
            state: row.state,
            file_identity: row.file_identity,
        })
        .collect();
    let root = root.to_owned();
    let actions = tokio::task::spawn_blocking(move || recover_files(&root, stored))
        .await
        .map_err(std::io::Error::other)??;
    for action in actions {
        match action {
            RecoveryAction::Delete(id) => {
                queries::remove_bash_output::Query { id: &id }
                    .run(&mut *db)
                    .await?;
            }
            RecoveryAction::Interrupt { id, len, ended_ms } => {
                queries::settle_bash_output::Query {
                    state: "interrupted",
                    exit_code: None,
                    total_bytes: len,
                    truncated: 1,
                    ended_ms,
                    id: &id,
                }
                .run(&mut *db)
                .await?;
            }
        }
    }
    Ok(())
}

/// Reconcile the private spool namespace before committing the matching receipt changes.
/// The caller holds the Host lock and the SQLite write transaction throughout.
fn recover_files(root: &Path, stored: Vec<RecoveryReceipt>) -> io::Result<Vec<RecoveryAction>> {
    let (dir, at) = match artifact_dir(root, false) {
        Ok(dir) => dir,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(stored
                .into_iter()
                .map(|receipt| RecoveryAction::Delete(receipt.id))
                .collect());
        }
        Err(error) => return Err(error),
    };
    let mut actions = Vec::new();
    let mut retained = std::collections::BTreeSet::new();
    for RecoveryReceipt {
        id,
        state,
        file_identity,
    } in stored
    {
        let file = match spool(&dir, &at, &id) {
            Ok(file) => file,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::InvalidData
                ) =>
            {
                actions.push(RecoveryAction::Delete(id));
                continue;
            }
            Err(error) => return Err(error),
        };
        if identity(&file)? != file_identity {
            actions.push(RecoveryAction::Delete(id));
            continue;
        }
        if state == "writing" && lock(&file, true)? {
            file.set_permissions(fs::Permissions::from_mode(0o400))?;
            file.sync_all()?;
            let len = i64::try_from(file.metadata()?.len()).map_err(io::Error::other)?;
            let ended_ms = i64::try_from(now()).map_err(io::Error::other)?;
            actions.push(RecoveryAction::Interrupt {
                id: id.clone(),
                len,
                ended_ms,
            });
        }
        retained.insert(id);
    }
    for entry in fs::read_dir(&at)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|s| s.strip_suffix(".bashlog"))
            .filter(|s| s.starts_with(ID_PREFIX))
        else {
            continue;
        };
        if retained.contains(id) {
            continue;
        }
        match open_spool(&dir, &entry.path()) {
            Ok(file) if lock(&file, true)? => fs::remove_file(at.join(filename(id)))?,
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                // Unlink an unsafe leaf without following it or descending into a directory.
                if !entry.file_type()?.is_dir() {
                    fs::remove_file(at.join(filename(id)))?;
                }
            }
            Err(error) => return Err(error),
        }
    }
    dir.sync_all()?;
    Ok(actions)
}

#[cfg(test)]
#[path = "bash_output_tests.rs"]
mod tests;
