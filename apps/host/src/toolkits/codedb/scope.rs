//! The adapter has already authorized this attempt. Bind its descriptor to
//! the same directories and Git linkage, not merely to their path spellings.
use super::{Failure, Result, isolation};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{File, Metadata, OpenOptions},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use uuid::Uuid;

// Exact upstream Linux assets, not a version claimed by an untrusted executable.
// https://github.com/justrach/codedb/releases/expanded_assets/v0.2.5866
fn checksum() -> Result<&'static str> {
    match (env::consts::OS, env::consts::ARCH) {
        ("linux", "x86_64") => {
            Ok("c79f0175b3e32fb45f4991bb6721b4b9ceb26419831a1baeddddf2b5c920f5d8")
        }
        ("linux", "aarch64") => {
            Ok("2d22727fc19df2e361ba200ff6fddfeaa68a32c866ea8a4bd7f74ffd2e216b54")
        }
        _ => Err(Failure::Unavailable),
    }
}

fn owned(m: &Metadata) -> bool {
    // SAFETY: query-only libc call.
    m.uid() == 0 || m.uid() == unsafe { libc::geteuid() }
}

pub(super) fn safe_directory(path: &Path) -> bool {
    path.is_absolute()
        && path.ancestors().all(|p| {
            p.symlink_metadata().is_ok_and(|m| {
                m.is_dir()
                    && owned(&m)
                    && (m.mode() & 0o022 == 0
                        || (p != path && m.uid() == 0 && m.mode() & 0o1000 != 0))
            })
        })
        && path
            .canonicalize()
            .is_ok_and(|p| p.as_os_str() == path.as_os_str())
}

pub(super) fn executable(path: &Path) -> bool {
    path.parent().is_some_and(safe_directory)
        && path.symlink_metadata().is_ok_and(|m| {
            m.is_file() && owned(&m) && m.mode() & 0o6022 == 0 && m.mode() & 0o111 != 0
        })
}

// Only Git is resolved from the Host's PATH. Never resolve in provider cwd.
fn trusted_git(data: &Path, git: &Path) -> bool {
    !git.starts_with(data) && git.file_name().is_some_and(|n| n == "git") && executable(git)
}

pub(super) fn host_git(data: &Path) -> Option<PathBuf> {
    env::split_paths(&env::var_os("PATH")?)
        .filter(|p| p.is_absolute())
        .filter_map(|dir| dir.join("git").canonicalize().ok())
        .find(|p| trusted_git(data, p))
}

type Stamp = (u64, u64, i64, i64);
fn stamp(m: &Metadata) -> Stamp {
    (m.dev(), m.ino(), m.ctime(), m.ctime_nsec())
}

fn regular(path: &Path) -> io::Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)?;
    let m = f.metadata()?;
    if !m.is_file() || m.nlink() != 1 || !owned(&m) {
        return Err(io::Error::other("unsafe file"));
    }
    Ok(f)
}

fn pinned_binary(path: &Path) -> io::Result<File> {
    if !path.starts_with("/nix/store") {
        return regular(path);
    }
    // Store optimization can hard-link identical immutable outputs.
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.uid() != 0 || meta.mode() & 0o222 != 0 {
        return Err(io::Error::other("mutable CodeDB store binary"));
    }
    Ok(file)
}

fn bounded(f: &File, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    f.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(Failure::Unavailable);
    }
    Ok(bytes)
}

fn line(path: &Path) -> Result<String> {
    let mut text =
        String::from_utf8(bounded(&regular(path)?, 8192)?).map_err(|_| Failure::Scope)?;
    if text.ends_with('\n') {
        text.pop();
    }
    if text.is_empty() || text.contains(['\n', '\r', '\0']) {
        return Err(Failure::Scope);
    }
    Ok(text)
}

fn identifier(name: &str) -> bool {
    Uuid::try_parse(name).is_ok_and(|u| u.get_version_num() == 4 && u.to_string() == name)
}

struct Binding {
    stamp: String,
    common: PathBuf,
}

fn binding(data: &Path, tree: &Path, git: &Path) -> Result<Binding> {
    let relative = tree.strip_prefix(data).map_err(|_| Failure::Scope)?;
    let parts: Vec<_> = relative
        .to_str()
        .ok_or(Failure::Scope)?
        .split('/')
        .collect();
    if !matches!(parts.as_slice(), ["missions", m, "workers", a] if identifier(m) && identifier(a))
        || !safe_directory(data)
        || !safe_directory(tree)
        || !trusted_git(data, git)
    {
        return Err(Failure::Scope);
    }
    let marker = tree.join(".git");
    let link = line(&marker)?;
    let raw = link.strip_prefix("gitdir: ").ok_or(Failure::Scope)?;
    let declared = tree.join(raw);
    let admin = declared.canonicalize()?;
    if Path::new(raw).is_absolute() && declared.as_os_str() != admin.as_os_str() {
        return Err(Failure::Scope);
    }
    let worktrees = admin.parent().ok_or(Failure::Scope)?;
    let common = worktrees.parent().ok_or(Failure::Scope)?.to_owned();
    let back = admin.join("gitdir");
    if !safe_directory(&admin)
        || worktrees.file_name().is_none_or(|n| n != "worktrees")
        || common.starts_with(tree)
        || tree.starts_with(&common)
        || admin.join(line(&back)?).canonicalize()? != marker
        || admin.join(line(&admin.join("commondir"))?).canonicalize()? != common
    {
        return Err(Failure::Scope);
    }
    let mut hash = Sha256::new();
    for path in [data, tree, &admin, &common] {
        let m = path.symlink_metadata()?;
        hash.update(path.as_os_str().as_encoded_bytes());
        hash.update(m.dev().to_le_bytes());
        hash.update(m.ino().to_le_bytes());
    }
    for path in [marker.as_path(), &back, git] {
        hash.update(format!("{:?}", stamp(&path.symlink_metadata()?)));
    }
    // A commit advances the branch, not the identity of its symbolic ref.
    let head = line(&admin.join("HEAD"))?;
    if head != format!("ref: refs/heads/sakti/w/{}/{}", parts[1], parts[3]) {
        return Err(Failure::Scope);
    }
    hash.update(head);
    Ok(Binding {
        stamp: format!("{:x}", hash.finalize()),
        common,
    })
}

fn checkout(data: &Path, tree: &Path, git: &Path, commit: Option<&str>) -> Result<Binding> {
    if !safe_directory(data) || !safe_directory(tree) || !trusted_git(data, git) {
        return Err(Failure::Scope);
    }
    let mut marker = tree.join(".git");
    let (admin, common) = if commit.is_some() && safe_directory(&tree.join("objects")) {
        marker = tree.join("objects");
        (tree.to_owned(), tree.to_owned())
    } else if safe_directory(&marker) {
        (marker.clone(), marker.clone())
    } else {
        let link = line(&marker)?;
        let admin = tree
            .join(link.strip_prefix("gitdir: ").ok_or(Failure::Scope)?)
            .canonicalize()?;
        if !safe_directory(&admin) {
            return Err(Failure::Scope);
        }
        let common = match admin.join("commondir").symlink_metadata() {
            Ok(_) => admin.join(line(&admin.join("commondir"))?).canonicalize()?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => admin.clone(),
            Err(e) => return Err(e.into()),
        };
        (admin, common)
    };
    if !safe_directory(&common) {
        return Err(Failure::Scope);
    }
    if commit.is_some()
        && !common
            .join("objects/info/alternates")
            .symlink_metadata()
            .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
    {
        return Err(Failure::Scope);
    }
    let mut hash = Sha256::new();
    hash.update(b"authorized-checkout");
    hash.update(commit.unwrap_or_default());
    for path in [data, tree, &marker, &admin, &common, git] {
        let m = path.symlink_metadata()?;
        hash.update(path.as_os_str().as_encoded_bytes());
        hash.update(m.dev().to_le_bytes());
        hash.update(m.ino().to_le_bytes());
    }
    Ok(Binding {
        stamp: format!("{:x}", hash.finalize()),
        common,
    })
}

type ProjectPinned = fn(&Path, &str, &Path) -> Result<std::collections::BTreeSet<String>>;

pub(crate) struct Scope {
    pub(super) data: PathBuf,
    pub(super) tree: PathBuf,
    pub(super) anchor: File,
    pub(super) git: PathBuf,
    pub(crate) stamp: String,
    pub(super) pin: File,
    common: PathBuf,
    managed_binary: PathBuf,
    pub(super) commit: Option<String>,
    pub(super) project_pinned: Option<ProjectPinned>,
    worker: bool,
    binary_stamp: Stamp,
    #[cfg(test)]
    pub(super) peer: Option<PathBuf>,
}

impl Scope {
    pub(super) fn open(data: &Path, tree: &Path, git: &Path) -> Result<Self> {
        Self::checked(Self::bind(data, tree, git)?)
    }

    pub(crate) fn authorized(
        data: &Path,
        tree: &Path,
        commit: Option<String>,
        project_pinned: ProjectPinned,
    ) -> Result<Self> {
        let git = host_git(data).ok_or(Failure::Unavailable)?;
        let bound = checkout(data, tree, &git, commit.as_deref())?;
        let binary = env::var_os("SAKTI_CODEDB_BIN")
            .map(PathBuf::from)
            .unwrap_or_else(|| data.join("tools/bin/codedb"));
        let mut scope = Self::new(data, tree, &git, binary, bound, commit, false)?;
        scope.project_pinned = Some(project_pinned);
        Self::checked(scope)
    }

    fn checked(scope: Self) -> Result<Self> {
        let bytes = bounded(&scope.pin, 8 * 1024 * 1024)?;
        if format!("{:x}", Sha256::digest(&bytes)) != checksum()? || !isolation::available() {
            return Err(Failure::Unavailable);
        }
        scope.verify()?;
        Ok(scope)
    }

    fn bind(data: &Path, tree: &Path, git: &Path) -> Result<Self> {
        Self::new(
            data,
            tree,
            git,
            data.join("tools/bin/codedb"),
            binding(data, tree, git)?,
            None,
            true,
        )
    }

    fn new(
        data: &Path,
        tree: &Path,
        git: &Path,
        managed_binary: PathBuf,
        bound: Binding,
        commit: Option<String>,
        worker: bool,
    ) -> Result<Self> {
        if !executable(&managed_binary) {
            return Err(Failure::Unavailable);
        }
        let pin = pinned_binary(&managed_binary)?;
        let binary_stamp = stamp(&pin.metadata()?);
        Ok(Self {
            data: data.to_owned(),
            tree: tree.to_owned(),
            anchor: File::open(tree)?,
            git: git.to_owned(),
            stamp: bound.stamp,
            pin,
            common: bound.common,
            managed_binary,
            commit,
            project_pinned: None,
            worker,
            binary_stamp,
            #[cfg(test)]
            peer: None,
        })
    }

    pub(super) fn verify(&self) -> Result<()> {
        let path = &self.managed_binary;
        let anchor = self.anchor.metadata()?;
        let tree = self.tree.symlink_metadata()?;
        let bound = if self.worker {
            binding(&self.data, &self.tree, &self.git)?
        } else {
            checkout(&self.data, &self.tree, &self.git, self.commit.as_deref())?
        };
        if bound.stamp != self.stamp
            || (anchor.dev(), anchor.ino()) != (tree.dev(), tree.ino())
            || !executable(path)
            || stamp(&path.symlink_metadata()?) != self.binary_stamp
            || stamp(&self.pin.metadata()?) != self.binary_stamp
        {
            return Err(Failure::Stale);
        }
        Ok(())
    }

    pub(super) fn excludes(&self) -> Result<Vec<u8>> {
        let info = self.common.join("info");
        match info.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Ok(_) if safe_directory(&info) => {}
            _ => return Err(Failure::Scope),
        }
        match regular(&info.join("exclude")) {
            Ok(file) => bounded(&file, 256 * 1024),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(_) => Err(Failure::Scope),
        }
    }

    #[cfg(test)]
    pub(super) fn controlled(data: &Path, tree: &Path, peer: PathBuf) -> Result<Self> {
        let git = host_git(data).ok_or(Failure::Unavailable)?;
        let mut scope = Self::bind(data, tree, &git)?;
        scope.peer = Some(peer);
        Ok(scope)
    }
}

pub(crate) fn checkout_identity(data: &Path, tree: &Path, commit: Option<&str>) -> Result<String> {
    let git = host_git(data).ok_or(Failure::Unavailable)?;
    Ok(checkout(data, tree, &git, commit)?.stamp)
}
