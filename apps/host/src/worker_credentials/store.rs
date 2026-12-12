//! Linux descriptor-relative traversal mirrors builds::projection::Dir. Parent
//! descriptors stay open through lookup and publication. Only constant slot
//! components and private UUID temporary names are ever appended.
use super::{Slot, wire};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    },
    path::{Component, Path, PathBuf},
    sync::Mutex,
};

pub(super) static PI_FILES: Mutex<()> = Mutex::new(());
const MAX_FILE: u64 = 16384;

fn unsafe_store() -> io::Error {
    io::Error::other("unsafe credential storage")
}

fn owned(m: &fs::Metadata) -> bool {
    // SAFETY: geteuid takes no pointers and cannot fail.
    m.uid() == unsafe { libc::geteuid() }
}

struct Dir(File);

impl Dir {
    fn open(path: &Path) -> io::Result<Self> {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)
            .map(Self)
    }

    fn at(&self, name: &Path) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", self.0.as_raw_fd())).join(name)
    }

    fn checked(self) -> io::Result<Self> {
        let m = self.0.metadata()?;
        if !owned(&m) || m.mode() & 0o022 != 0 {
            return Err(unsafe_store());
        }
        Ok(self)
    }

    fn root(path: &Path) -> io::Result<Self> {
        if !path.is_absolute() || path.parent().is_none() {
            return Err(unsafe_store());
        }
        let mut dir = Self::open(Path::new("/"))?;
        for component in path.components() {
            match component {
                Component::RootDir => (),
                Component::Normal(name) => dir = Self::open(&dir.at(Path::new(name)))?,
                _ => return Err(unsafe_store()),
            }
        }
        dir.checked()
    }

    fn descend(&self, name: &str, create: bool) -> io::Result<Option<Self>> {
        let path = self.at(Path::new(name));
        let dir = match Self::open(&path) {
            Ok(dir) => dir,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if !create {
                    return Ok(None);
                }
                match fs::DirBuilder::new().mode(0o700).create(&path) {
                    Ok(()) => self.0.sync_all()?,
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                    Err(e) => return Err(e),
                }
                Self::open(&path)?
            }
            Err(e) => return Err(e),
        };
        dir.checked().map(Some)
    }
}

struct Entry {
    dir: Dir,
    path: PathBuf,
    field: &'static str,
}

impl Entry {
    fn open(root: &Path, slot: Slot, create: bool) -> io::Result<Option<Self>> {
        let field = slot.field.ok_or_else(unsafe_store)?;
        let mut dir = Dir::root(root)?;
        for part in ["harnesses", slot.agent] {
            let Some(next) = dir.descend(part, create)? else {
                return Ok(None);
            };
            dir = next;
        }
        let path = if slot.agent == "pi" {
            let Some(auth) = dir.descend("worker-auth", create)? else {
                return Ok(None);
            };
            dir = auth;
            dir.at(Path::new(&format!("{}.json", slot.provider)))
        } else {
            dir.at(Path::new("worker-auth.json"))
        };
        Ok(Some(Self { dir, path, field }))
    }

    fn load(&self) -> io::Result<Option<String>> {
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(&self.path)
        {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let m = file.metadata()?;
        if !m.is_file()
            || !owned(&m)
            || !matches!(m.mode() & 0o7777, 0o400 | 0o600)
            || m.nlink() != 1
            || m.len() > MAX_FILE
        {
            return Err(unsafe_store());
        }
        let mut bytes = Vec::new();
        file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != m.len() {
            return Err(unsafe_store());
        }
        wire::private_key(&bytes, self.field)
            .map(Some)
            .ok_or_else(unsafe_store)
    }

    fn publish(&self, key: &str) -> io::Result<()> {
        let name = format!(".worker-{}.tmp", uuid::Uuid::new_v4());
        let tmp = self.dir.at(Path::new(&name));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&tmp)?;
        let result = (|| {
            let m = file.metadata()?;
            if !owned(&m) || m.mode() & 0o7777 != 0o600 || m.nlink() != 1 {
                return Err(unsafe_store());
            }
            let data = serde_json::to_vec(&serde_json::json!({(self.field):key}))
                .map_err(|_| unsafe_store())?;
            file.write_all(&data)?;
            file.sync_all()?;
            fs::rename(&tmp, &self.path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result?;
        self.dir.0.sync_all()
    }
}

pub(super) fn read(root: &Path, slot: Slot) -> io::Result<Option<String>> {
    match Entry::open(root, slot, false)? {
        Some(entry) => entry.load(),
        None => Ok(None),
    }
}

/// Called with the slot's state lock. Reject unsafe old files even on DELETE.
/// Unchanged saves preserve the existing inode and verification generation.
pub(super) fn replace(root: &Path, slot: Slot, key: Option<&str>) -> io::Result<bool> {
    let _scan = if slot.agent == "pi" {
        Some(PI_FILES.lock().map_err(|_| unsafe_store())?)
    } else {
        None
    };
    let Some(entry) = Entry::open(root, slot, key.is_some())? else {
        return Ok(false);
    };
    let previous = entry.load()?;
    if key == previous.as_deref() {
        return Ok(false);
    }
    match key {
        Some(key) => entry.publish(key)?,
        None => {
            fs::remove_file(&entry.path)?;
            entry.dir.0.sync_all()?;
        }
    }
    Ok(true)
}
