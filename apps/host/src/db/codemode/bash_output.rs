//! Blocking, private Bash spools. SQLite serializes admission/eviction; the file
//! lock follows the open description (including duplicates passed as pipe stdin).
use super::super::{
    Policy,
    activity::{Scope, now},
    begin_immediate, open as connect,
};
use super::artifact_dir;
use rusqlite::{Connection, OptionalExtension, params};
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
const DDL: &str = include_str!("../../../sql/migrations/startup-codemode-bash-output.sql");
const RECEIPT: &str = "SELECT conversation_id,turn_id,script_id,ordinal,project_id,root_path,
    cwd_path,root_identity,cwd_identity,command,state,exit_code,truncated,file_identity,total_bytes
    FROM codemode_bash_output WHERE scope=?1 AND conversation_id=?2 AND id=?3 AND state!='writing'";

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
    fn parse(s: &str) -> rusqlite::Result<Self> {
        match s {
            "completed" => Ok(Self::Completed),
            "interrupted" => Ok(Self::Interrupted),
            "timed_out" => Ok(Self::TimedOut),
            _ => Err(rusqlite::Error::InvalidQuery),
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

fn delete_row(c: &Connection, id: &str) -> rusqlite::Result<()> {
    c.execute("DELETE FROM codemode_bash_output WHERE id=?1", [id])?;
    Ok(())
}

// Called under IMMEDIATE admission transaction. Physical-before-logical eviction
// means a crash can leave a missing body but never an unaccounted large body.
// Startup retires any such row; readers never reopen a different object.
fn reserve(c: &Connection, dir: &File, at: &Path) -> Result<(), String> {
    let mut q = c
        .prepare(
            "SELECT id,file_identity FROM codemode_bash_output
        WHERE state!='writing' ORDER BY ended_ms,id",
        )
        .map_err(unavailable)?;
    let rows = q
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
        })
        .map_err(unavailable)?;
    for row in rows {
        let (id, saved) = row.map_err(unavailable)?;
        match spool(dir, at, &id) {
            Ok(file) => {
                if !lock(&file, true).map_err(unavailable)? {
                    continue;
                }
                if identity(&file).map_err(unavailable)? != saved {
                    return Err(UNAVAILABLE.into());
                }
                fs::remove_file(at.join(filename(&id))).map_err(unavailable)?;
                dir.sync_all().map_err(unavailable)?;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(unavailable(e)),
        }
        delete_row(c, &id).map_err(unavailable)?;
        return Ok(());
    }
    Err("Bash output storage busy; retry after active commands or readers finish".into())
}

pub(crate) struct Writer {
    db: Connection,
    file: File,
    log: Log,
    bytes: usize,
    settled: bool,
    faulted: bool,
}
impl Writer {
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
        let dirs = Dirs::at(&owner).map_err(unavailable)?;
        // Never create private state inside a caller's checkout. Resolve the Host
        // directory (not caller-controlled path components) before creating a spool.
        let home = fs::canonicalize(root).map_err(unavailable)?;
        if home.starts_with(&owner.worktree_root)
            || owner
                .worktree_root
                .starts_with(home.join("codemode-artifacts"))
        {
            return Err(UNAVAILABLE.into());
        }
        let db = connect(root.join("host.sqlite3"), Policy::Worker).map_err(unavailable)?;
        let tx = begin_immediate(&db).map_err(unavailable)?;
        let (dir, at) = artifact_dir(root, true).map_err(unavailable)?;
        // Allocate the call key before pruning: a duplicate reservation must not evict an older log.
        let mut reservation = None;
        for _ in 0..8 {
            let id = new_id();
            let inserted = tx.execute("INSERT INTO codemode_bash_output(id,scope,conversation_id,turn_id,script_id,
            ordinal,project_id,root_path,cwd_path,root_identity,cwd_identity,file_identity,
            command,state,started_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,x'',?12,'writing',?13)
            ON CONFLICT(id) DO NOTHING",
            params![id, owner.scope.key(), owner.conversation_id, owner.turn_id, owner.script_id,
                owner.ordinal, owner.project_id, owner.worktree_root.as_os_str().as_bytes(),
                owner.cwd.as_os_str().as_bytes(), dirs.0, dirs.1, command, now()]).map_err(unavailable)?;
            if inserted == 0 {
                continue;
            }
            let path = at.join(filename(&id));
            match OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&path)
            {
                Ok(file) => {
                    reservation = Some((id, path, file));
                    break;
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    delete_row(&tx, &id).map_err(unavailable)?;
                }
                Err(e) => return Err(unavailable(e)),
            }
        }
        let (id, path, file) = reservation.ok_or(UNAVAILABLE)?;
        let publish = || -> Result<(), String> {
            if !lock(&file, true).map_err(unavailable)? {
                return Err(UNAVAILABLE.into());
            }
            dir.sync_all().map_err(unavailable)?;
            // The first spool may also have created the private directory.
            File::open(proc_fd(&dir).join(".."))
                .and_then(|parent| parent.sync_all())
                .map_err(unavailable)?;
            tx.execute(
                "UPDATE codemode_bash_output SET file_identity=?2 WHERE id=?1",
                params![id, identity(&file).map_err(unavailable)?],
            )
            .map_err(unavailable)?;
            // The new reservation counts as one slot. Only evict after its
            // empty body and metadata exist; no command can write pre-commit.
            if tx
                .query_row(
                    "SELECT count(*) > ?1 FROM codemode_bash_output",
                    [SLOTS],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(unavailable)?
            {
                reserve(&tx, &dir, &at)?;
            }
            tx.commit().map_err(unavailable)
        };
        if let Err(e) = publish() {
            let _ = fs::remove_file(path);
            return Err(e);
        }
        Ok(Self {
            db,
            file,
            log: Log {
                id,
                owner,
                command: command.to_owned(),
                dirs,
                status: Status::Interrupted,
                exit_code: None,
                truncated: false,
            },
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
        let n = self
            .db
            .execute(
                "UPDATE codemode_bash_output SET state=?2,exit_code=?3,total_bytes=?4,
            truncated=?5,ended_ms=max(started_ms,?6) WHERE id=?1 AND state='writing'",
                params![
                    self.log.id,
                    status.key(),
                    exit,
                    bytes,
                    self.log.truncated,
                    now()
                ],
            )
            .map_err(unavailable)?;
        if n != 1 {
            return Err(UNAVAILABLE.into());
        }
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

fn scoped(
    root: &Path,
    scope: Scope,
    conversation: &str,
    id: &str,
) -> Result<Option<(Log, File)>, String> {
    if !valid_id(id) || conversation.is_empty() {
        return Ok(None);
    }
    let db = connect(root.join("host.sqlite3"), Policy::Observation).map_err(unavailable)?;
    let row = db
        .query_row(RECEIPT, params![scope.key(), conversation, id], |r| {
            let path = |i: usize| {
                r.get::<_, Vec<u8>>(i)
                    .map(|b| PathBuf::from(OsString::from_vec(b)))
            };
            let owner = Owner {
                scope,
                conversation_id: r.get(0)?,
                turn_id: r.get(1)?,
                script_id: r.get(2)?,
                ordinal: r.get(3)?,
                project_id: r.get(4)?,
                worktree_root: path(5)?,
                cwd: path(6)?,
            };
            let log = Log {
                id: id.to_owned(),
                owner,
                dirs: Dirs(r.get(7)?, r.get(8)?),
                command: r.get(9)?,
                status: Status::parse(&r.get::<_, String>(10)?)?,
                exit_code: r.get(11)?,
                truncated: r.get(12)?,
            };
            Ok((log, r.get::<_, Vec<u8>>(13)?, r.get::<_, u64>(14)?))
        })
        .optional()
        .map_err(unavailable)?;
    let Some((log, file_id, bytes)) = row else {
        return Ok(None);
    };
    let Ok(dirs) = Dirs::at(&log.owner) else {
        return Ok(None);
    };
    if dirs.0 != log.dirs.0 || dirs.1 != log.dirs.1 {
        return Ok(None);
    }
    let (dir, at) = artifact_dir(root, false).map_err(unavailable)?;
    let file = match spool(&dir, &at, id) {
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

pub(crate) fn lookup(
    root: &Path,
    scope: Scope,
    conversation_id: &str,
    id: &str,
) -> Result<Option<Log>, String> {
    Ok(scoped(root, scope, conversation_id, id)?.map(|(log, _)| log))
}
pub(crate) fn open(
    root: &Path,
    scope: Scope,
    conversation_id: &str,
    id: &str,
) -> Result<Option<(Log, File)>, String> {
    scoped(root, scope, conversation_id, id)
}

// Called inside Host startup's existing transaction, before dispatch. Only this
// namespace is swept; legacy overflow files/receipts are never touched.
pub(super) fn install(c: &Connection) -> rusqlite::Result<()> {
    c.execute_batch(DDL)?;
    c.prepare(RECEIPT)?;
    // Validate the shape as well as column names: a colliding table lacking
    // unique keys or lifecycle constraints is not a successful migration.
    let sql: String = c.query_row(
        "SELECT sql FROM sqlite_schema WHERE type='table' AND name='codemode_bash_output'",
        [],
        |r| r.get(0),
    )?;
    fn body(sql: &str) -> Option<&str> {
        sql.split_once('(')
            .map(|(_, body)| body.trim_end().trim_end_matches(';'))
    }
    if body(DDL) != body(&sql) {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let name: Vec<u8> = c.query_row(
        "SELECT CAST(file AS BLOB) FROM pragma_database_list WHERE name='main'",
        [],
        |r| r.get(0),
    )?;
    let db_path = PathBuf::from(OsString::from_vec(name));
    if db_path
        .file_name()
        .is_none_or(|name| name != "host.sqlite3")
    {
        return Ok(());
    }
    let root = db_path.parent().ok_or(rusqlite::Error::InvalidQuery)?;
    let fail = |_: io::Error| rusqlite::Error::InvalidQuery;
    let (dir, at) = match artifact_dir(root, false) {
        Ok(dir) => dir,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            c.execute("DELETE FROM codemode_bash_output", [])?;
            return Ok(());
        }
        Err(e) => return Err(fail(e)),
    };
    let stored = {
        let mut q =
            c.prepare("SELECT id,state,file_identity FROM codemode_bash_output ORDER BY id")?;
        q.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Vec<u8>>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (id, state, saved) in stored {
        let file = match spool(&dir, &at, &id) {
            Ok(file) => file,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::InvalidData
                ) =>
            {
                delete_row(c, &id)?;
                continue;
            }
            Err(e) => return Err(fail(e)),
        };
        if identity(&file).map_err(fail)? != saved {
            // A replacement object is never the retained body. Expire this
            // receipt; the orphan sweep handles the private name separately.
            delete_row(c, &id)?;
            continue;
        }
        if state == "writing" && lock(&file, true).map_err(fail)? {
            file.set_permissions(fs::Permissions::from_mode(0o400))
                .map_err(fail)?;
            file.sync_all().map_err(fail)?;
            let len = file.metadata().map_err(fail)?.len();
            // An uncertain exit or missing tail is never presented as a complete log.
            c.execute("UPDATE codemode_bash_output SET state='interrupted',exit_code=NULL,
                truncated=1,total_bytes=?2,ended_ms=max(started_ms,?3) WHERE id=?1 AND state='writing'",
                params![id, len, now()])?;
        }
    }
    for entry in fs::read_dir(&at).map_err(fail)? {
        let entry = entry.map_err(fail)?;
        let name = entry.file_name();
        // Sweep retired formats as well as current IDs within the Bash spool namespace.
        let Some(id) = name
            .to_str()
            .and_then(|s| s.strip_suffix(".bashlog"))
            .filter(|s| s.starts_with(ID_PREFIX))
        else {
            continue;
        };
        let found: bool = c.query_row(
            "SELECT EXISTS(SELECT 1 FROM codemode_bash_output WHERE id=?1)",
            [id],
            |r| r.get(0),
        )?;
        if !found {
            match open_spool(&dir, &entry.path()) {
                Ok(file) if lock(&file, true).map_err(fail)? => {
                    fs::remove_file(at.join(filename(id))).map_err(fail)?;
                }
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                    // Unlink an unsafe leaf without opening a target or
                    // descending into an unexpected directory.
                    if !entry.file_type().map_err(fail)?.is_dir() {
                        fs::remove_file(at.join(filename(id))).map_err(fail)?;
                    }
                }
                Err(e) => return Err(fail(e)),
            }
        }
    }
    dir.sync_all().map_err(fail)?;
    Ok(())
}

#[cfg(test)]
#[path = "bash_output_tests.rs"]
mod tests;
