//! Only regular, visible, single-link files enter a private projection. The
//! upstream scanner never opens the checkout, its .git link or its snapshots.
//! Recheck the complete visible set before releasing even a non-path result.
use super::{
    Failure, Result, isolation,
    scope::{Scope, safe_directory},
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::CString,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
};
use tokio::{io::AsyncReadExt, process::Command};

const PATH_BYTES: usize = 2 * 1024 * 1024;
pub(crate) const FILE_BYTES: u64 = 2 * 1024 * 1024;
pub(crate) const TOTAL_BYTES: u64 = 64 * 1024 * 1024;
pub(crate) const MAX_FILES: usize = 16_384;

pub(crate) fn allowed(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 2048
        && path.split('/').count() <= 64
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path.split('/').all(|name| {
            !matches!(
                name,
                "" | "."
                    | ".."
                    | ".git"
                    | ".gitattributes"
                    | ".gitignore"
                    | ".gitmodules"
                    | "codedb.snapshot"
                    | ".sakti"
                    | "CACHEDIR.TAG"
            ) && !name.starts_with(".codedb")
                && !name.starts_with(".env")
        })
}

fn directory(path: &Path) -> Result<()> {
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e.into()),
        _ => {}
    }
    if !safe_directory(path) || path.symlink_metadata()?.mode() & 0o077 != 0 {
        return Err(Failure::Scope);
    }
    Ok(())
}

#[derive(PartialEq, Eq)]
pub(super) struct Manifest {
    files: BTreeSet<String>,
    digest: [u8; 32],
}

impl Manifest {
    pub(super) fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub(super) fn contains(&self, path: &str, directory: bool) -> bool {
        if !directory {
            return self.files.contains(path);
        }
        let prefix = format!("{path}/");
        path == "." || self.files.iter().any(|p| p.starts_with(&prefix))
    }
}

pub(super) struct Lease {
    dir: PathBuf,
    _lock: File,
}

impl Lease {
    pub(super) fn acquire(scope: &Scope) -> Result<Self> {
        scope.verify()?;
        let tools = scope.data.join("tools");
        match fs::DirBuilder::new().mode(0o700).create(&tools) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e.into()),
            _ => {}
        }
        if !safe_directory(&tools) {
            return Err(Failure::Scope);
        }
        let cache = tools.join("codedb");
        directory(&cache)?;
        let mut key = Sha256::new();
        key.update(scope.tree.as_os_str().as_encoded_bytes());
        if let Some(commit) = &scope.commit {
            key.update([0]);
            key.update(commit);
        }
        let key = format!("{:x}", key.finalize());
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(cache.join(format!("{key}.lock")))?;
        let meta = lock.metadata()?;
        if !meta.is_file() || meta.nlink() != 1 || meta.mode() & 0o077 != 0 {
            return Err(Failure::Scope);
        }
        // At most one scanner per checkout, even across provider processes.
        // A contending Worker gets a recoverable busy result, never a stale view.
        lock.try_lock().map_err(|_| Failure::Busy)?;
        let dir = cache.join(key);
        // An interrupted generation (including a SIGKILL) is never reopened.
        match fs::remove_dir_all(&dir) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        directory(&dir)?;
        let lease = Self { dir, _lock: lock };
        let git = lease.dir.join("git");
        for leaf in ["objects", "refs", "info"] {
            fs::create_dir_all(git.join(leaf))?;
        }
        fs::write(git.join("HEAD"), b"ref: refs/heads/empty\n")?;
        Ok(lease)
    }

    pub(super) fn source(&self) -> PathBuf {
        self.dir.join("source")
    }

    pub(super) fn home(&self) -> PathBuf {
        self.dir.join("home")
    }

    // A fresh empty Git index treats even tracked files as candidates for
    // exclusion. Use Git's ignore engine, not a partial glob imitation. Never
    // load checkout Git config, hooks, attributes, filters, objects or index.
    async fn candidates(&self, scope: &Scope, extra: Option<&Path>) -> Result<Vec<u8>> {
        let git = self.dir.join("git");
        fs::write(git.join("info/exclude"), scope.excludes()?)?;
        let mut cmd = Command::new(&scope.git);
        cmd.current_dir(&scope.tree)
            .env_clear()
            .env("LC_ALL", "C")
            .env("PATH", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_ATTR_NOSYSTEM", "1")
            .env("GIT_EXEC_PATH", "/dev/null")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_DIR", git)
            .env("GIT_WORK_TREE", &scope.tree)
            .args([
                "--no-pager",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.excludesFile=/dev/null",
                "ls-files",
                "--full-name",
                "--others",
                "-z",
            ]);
        if let Some(excludes) = extra {
            cmd.arg("--exclude-from").arg(excludes);
        } else {
            cmd.arg("--exclude-standard");
        }
        cmd.arg("--")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        isolation::local(&mut cmd);
        let mut child = cmd.spawn()?;
        let mut output = Vec::new();
        let mut diagnostic = [0u8];
        let mut stdout = child
            .stdout
            .take()
            .ok_or(Failure::Unavailable)?
            .take(PATH_BYTES as u64 + 1);
        let mut stderr = child.stderr.take().ok_or(Failure::Unavailable)?;
        // Git may warn and skip an unreadable ignore file with exit status 0.
        tokio::try_join!(
            async {
                if stderr.read(&mut diagnostic).await? != 0 {
                    return Err(Failure::Scope);
                }
                Ok(())
            },
            async {
                if stdout.read_to_end(&mut output).await? > PATH_BYTES {
                    return Err(Failure::Unavailable);
                }
                Ok(())
            }
        )?;
        if (!output.is_empty() && !output.ends_with(&[0])) || !child.wait().await?.success() {
            return Err(Failure::Cold);
        }
        Ok(output)
    }

    async fn visible(&self, scope: &Scope) -> Result<Vec<u8>> {
        let git = self.candidates(scope, None).await?;
        // The pin treats .codedbignore independently of .gitignore. Apply
        // both as exclusions, never letting a negation in one undo the other.
        let Some(ignore) = beneath(&scope.anchor, ".codedbignore")? else {
            return Ok(git);
        };
        let meta = ignore.metadata()?;
        if !meta.is_file() || meta.nlink() != 1 || meta.len() > 256 * 1024 {
            return Err(Failure::Scope);
        }
        let mut policy = Vec::new();
        ignore.take(meta.len() + 1).read_to_end(&mut policy)?;
        if policy.len() as u64 != meta.len() || policy.contains(&0) {
            return Err(Failure::Scope);
        }
        let extra = self.dir.join("excludes");
        fs::write(&extra, policy)?;
        let db = self.candidates(scope, Some(&extra)).await?;
        let keep: BTreeSet<_> = db.split(|b| *b == 0).collect();
        let mut visible = Vec::new();
        for path in git.split(|b| *b == 0) {
            if !path.is_empty() && keep.contains(path) {
                visible.extend_from_slice(path);
                visible.push(0);
            }
        }
        Ok(visible)
    }

    pub(super) async fn unchanged(
        self: &Arc<Self>,
        scope: &Scope,
        manifest: &Manifest,
    ) -> Result<bool> {
        if scope.commit.is_some() {
            scope.verify()?;
            return Ok(true);
        }
        Ok(self.capture(scope, false).await? == *manifest)
    }

    pub(super) async fn capture(
        self: &Arc<Self>,
        scope: &Scope,
        publish: bool,
    ) -> Result<Manifest> {
        scope.verify()?;
        let source = self.source();
        if publish {
            directory(&source)?;
            directory(&self.home())?;
            fs::write(self.home().join("config"), b"max_versions = 1\n")?;
        }
        if let Some(pin) = &scope.commit {
            let root = scope.tree.clone();
            let pin = pin.clone();
            let lease = self.clone();
            let project = scope.project_pinned.ok_or(Failure::Scope)?;
            let manifest = tokio::task::spawn_blocking(move || {
                let files = project(&root, &pin, &lease.source())?;
                Ok::<_, Failure>(Manifest {
                    files,
                    digest: Sha256::digest(pin).into(),
                })
            })
            .await
            .map_err(|_| Failure::Unavailable)??;
            scope.verify()?;
            return Ok(manifest);
        }
        let candidates = self.visible(scope).await?;
        let mut cache_dirs = BTreeMap::new();
        let mut hash = Sha256::new();
        let mut total = 0;
        let mut files = BTreeSet::new();
        for (number, raw) in candidates.split(|b| *b == 0).enumerate() {
            if number > MAX_FILES {
                return Err(Failure::Unavailable);
            }
            if number % 32 == 0 {
                tokio::task::yield_now().await;
            }
            let Ok(path) = std::str::from_utf8(raw) else {
                continue;
            };
            if !allowed(path) || is_cache(&scope.anchor, path, &mut cache_dirs)? {
                continue;
            }
            let Some(file) = beneath(&scope.anchor, path)? else {
                continue;
            };
            let m = file.metadata()?;
            if !m.is_file() || m.nlink() != 1 || m.len() > FILE_BYTES {
                continue;
            }
            total += m.len();
            if total > TOTAL_BYTES {
                return Err(Failure::Unavailable);
            }
            let mut bytes = Vec::new();
            file.take(m.len() + 1).read_to_end(&mut bytes)?;
            if bytes.len() as u64 != m.len() {
                return Err(Failure::Stale);
            }
            if bytes.contains(&0) {
                continue;
            }
            hash.update(raw);
            hash.update([0]);
            hash.update(m.dev().to_le_bytes());
            hash.update(m.ino().to_le_bytes());
            hash.update(m.len().to_le_bytes());
            hash.update(&bytes);
            if publish {
                let target = source.join(path);
                fs::create_dir_all(target.parent().ok_or(Failure::Scope)?)?;
                File::create_new(target)?.write_all(&bytes)?;
            }
            files.insert(path.to_owned());
        }
        scope.verify()?;
        Ok(Manifest {
            files,
            digest: hash.finalize().into(),
        })
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

// The pin skips tagged cache subtrees. Conservatively exclude any marker,
// even when Git would hide the tag itself from the candidate list.
fn is_cache(anchor: &File, path: &str, seen: &mut BTreeMap<PathBuf, bool>) -> Result<bool> {
    for dir in Path::new(path).ancestors().skip(1) {
        let hit = match seen.get(dir) {
            Some(hit) => *hit,
            None => {
                let tag = dir.join("CACHEDIR.TAG");
                let found = beneath(anchor, tag.to_str().ok_or(Failure::Scope)?)?.is_some();
                seen.insert(dir.to_owned(), found);
                found
            }
        };
        if hit {
            return Ok(true);
        }
    }
    Ok(false)
}

fn beneath(anchor: &File, path: &str) -> Result<Option<File>> {
    #[repr(C)]
    struct How {
        flags: u64,
        mode: u64,
        resolve: u64,
    }
    let name = CString::new(path).map_err(|_| Failure::Scope)?;
    let how = How {
        flags: (libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NONBLOCK | libc::O_NOCTTY) as u64,
        mode: 0,
        // RESOLVE_BENEATH | NO_SYMLINKS | NO_MAGICLINKS | NO_XDEV
        resolve: 0x08 | 0x04 | 0x02 | 0x01,
    };
    // SAFETY: live directory fd, NUL-terminated bytes, exact open_how v0 ABI.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            anchor.as_raw_fd(),
            name.as_ptr(),
            &raw const how,
            size_of::<How>(),
        )
    };
    if fd < 0 {
        return match io::Error::last_os_error().raw_os_error() {
            Some(libc::ELOOP | libc::EXDEV | libc::ENOENT) => Ok(None),
            _ => Err(Failure::Stale),
        };
    }
    // SAFETY: openat2 returned an owned fd.
    Ok(Some(unsafe { File::from_raw_fd(fd as i32) }))
}
