//! Ownership of the packaged Host data directory.
//!
//! The guard holds the same `host.lock` that the Rust Host uses for its data
//! directory, so a Rust and a Blood Host cannot operate on one root at once.

use std::{
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
};

use anyhow::{anyhow, bail};

use crate::bootstrap_contract::{DATA_LOCK_FILE, DATABASE_FILE};

/// Owns the canonical data-directory path and its exclusive `host.lock`.
pub(crate) struct DataRoot {
    path: PathBuf,
    database: PathBuf,
    // Never unlink the lock file. Dropping this guard releases the OS lock.
    _lock: File,
}

impl DataRoot {
    pub(crate) fn acquire(path: &Path) -> anyhow::Result<Self> {
        validate_runtime_data_path(path)?;
        prepare_directory(path)?;
        let root = path
            .canonicalize()
            .map_err(|error| anyhow!("Could not resolve Host data directory: {error}"))?;
        validate_runtime_data_path(&root)?;
        let root_meta = fs::symlink_metadata(&root)
            .map_err(|error| anyhow!("Could not resolve Host data directory: {error}"))?;
        validate_directory(&root_meta)?;
        let lock = acquire_lock(&root)?;
        let database = root.join(DATABASE_FILE);
        validate_database_target(&database)?;
        Ok(Self {
            path: root,
            database,
            _lock: lock,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn database(&self) -> &Path {
        &self.database
    }
}

fn validate_runtime_data_path(path: &Path) -> anyhow::Result<()> {
    if path.to_str().is_none() {
        bail!("Host data directory must be valid UTF-8 for runtime sessions.");
    }
    Ok(())
}

fn prepare_directory(path: &Path) -> anyhow::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) => validate_directory(&meta),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let mut options = fs::DirBuilder::new();
            options.recursive(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                options.mode(0o700);
            }
            match options.create(path) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => {
                    return Err(anyhow!("Could not create Host data directory: {error}"));
                }
            }
            let meta = fs::symlink_metadata(path)
                .map_err(|error| anyhow!("Could not create Host data directory: {error}"))?;
            validate_directory(&meta)
        }
        Err(error) => Err(anyhow!("Could not create Host data directory: {error}")),
    }
}

fn validate_directory(meta: &fs::Metadata) -> anyhow::Result<()> {
    if meta.file_type().is_symlink() || !meta.is_dir() {
        bail!("Host data directory must be a real directory");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o022 != 0 {
            bail!("Host data directory must not be writable by another group or user");
        }
    }
    Ok(())
}

fn acquire_lock(root: &Path) -> anyhow::Result<File> {
    let path = root.join(DATA_LOCK_FILE);
    for _ in 0..8 {
        match private_lock_options().create_new(true).open(&path) {
            Ok(file) => return hold_lock(file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(anyhow!("Could not open Host data lock: {error}")),
        }

        let before = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(anyhow!("Could not open Host data lock: {error}")),
        };
        if before.file_type().is_symlink() || !before.is_file() {
            bail!("Host data lock must be a regular file");
        }
        let file = match private_lock_options().open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(anyhow!("Could not open Host data lock: {error}")),
        };
        let opened = file
            .metadata()
            .map_err(|error| anyhow!("Could not open Host data lock: {error}"))?;
        if opened.file_type().is_symlink() || !opened.is_file() || !same_file(&before, &opened) {
            bail!("Host data lock changed during acquisition");
        }
        return hold_lock(file);
    }
    bail!("Host data lock changed during acquisition");
}

fn private_lock_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true).write(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

fn hold_lock(file: File) -> anyhow::Result<File> {
    file.try_lock()
        .map_err(|error| anyhow!("Could not exclusively lock Host data directory: {error}"))?;
    Ok(file)
}

fn validate_database_target(path: &Path) -> anyhow::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => {
            bail!("Host database path must be a regular file")
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(anyhow!("Could not inspect Host database path: {error}")),
    }
}

#[cfg(unix)]
fn same_file(before: &fs::Metadata, opened: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    before.dev() == opened.dev() && before.ino() == opened.ino()
}

#[cfg(not(unix))]
fn same_file(_before: &fs::Metadata, _opened: &fs::Metadata) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use std::{
        collections::hash_map::RandomState,
        hash::{BuildHasher, Hasher},
        sync::atomic::{AtomicU64, Ordering},
    };

    use super::*;

    static NEXT: AtomicU64 = AtomicU64::new(0);

    struct TempRoot(PathBuf);

    impl TempRoot {
        fn new(name: &str) -> Self {
            let mut hasher = RandomState::new().build_hasher();
            hasher.write_u32(std::process::id());
            hasher.write(name.as_bytes());
            let suffix = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "sakti-bootstrap-root-{}-{}-{}-{}",
                hasher.finish(),
                std::process::id(),
                suffix,
                name
            ));
            let _ = fs::remove_dir_all(&path);
            Self(path)
        }

        fn base(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn acquire_creates_private_root_and_lock_and_keeps_database_uncreated() {
        let temp = TempRoot::new("fresh");
        let requested = temp.base().join("data");

        let root = DataRoot::acquire(&requested).unwrap();
        let expected = requested.canonicalize().unwrap();
        assert_eq!(root.path(), expected);
        assert_eq!(root.database(), expected.join(DATABASE_FILE));
        assert!(!root.database().exists());
        assert!(expected.join(DATA_LOCK_FILE).is_file());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(root.path()).unwrap().permissions().mode() & 0o777,
                0o700
            );
            assert_eq!(
                fs::metadata(root.path().join(DATA_LOCK_FILE))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn reopen_accepts_an_existing_rust_directory_and_preserves_database_bytes() {
        let temp = TempRoot::new("reopen");
        let requested = temp.base().join("data");
        fs::create_dir_all(&requested).unwrap();
        let database = requested.join(DATABASE_FILE);
        let sentinel = b"existing Rust Host database bytes";
        fs::write(&database, sentinel).unwrap();
        {
            let mut options = OpenOptions::new();
            options.read(true).write(true).create(true).truncate(false);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let lock = options.open(requested.join(DATA_LOCK_FILE)).unwrap();
            lock.try_lock().unwrap();
        }

        let expected_root = requested.canonicalize().unwrap();
        let first = DataRoot::acquire(&requested).unwrap();
        assert_eq!(first.path(), expected_root);
        assert_eq!(first.database(), expected_root.join(DATABASE_FILE));
        assert_eq!(fs::read(&database).unwrap(), sentinel);
        drop(first);
        assert_eq!(fs::read(&database).unwrap(), sentinel);

        let second = DataRoot::acquire(&requested).unwrap();
        assert_eq!(second.database(), expected_root.join(DATABASE_FILE));
        assert_eq!(fs::read(&database).unwrap(), sentinel);
    }

    #[test]
    fn contention_fails_for_both_blood_and_rust_host_lock_holders() {
        let temp = TempRoot::new("contention");
        let requested = temp.base().join("data");
        let root = DataRoot::acquire(&requested).unwrap();
        let database = root.database().to_path_buf();
        let error = DataRoot::acquire(&requested).err().unwrap().to_string();
        assert!(
            error.contains("Could not exclusively lock Host data directory"),
            "{error}"
        );
        let rust_style = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.path().join(DATA_LOCK_FILE))
            .unwrap();
        assert!(rust_style.try_lock().is_err());
        drop(root);
        let reopened = DataRoot::acquire(&requested).unwrap();
        assert_eq!(reopened.database(), database);
        drop(reopened);

        let external = TempRoot::new("rust-holder");
        fs::create_dir_all(external.base()).unwrap();
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(external.base().join(DATA_LOCK_FILE))
            .unwrap();
        lock.try_lock().unwrap();
        let error = DataRoot::acquire(external.base())
            .err()
            .unwrap()
            .to_string();
        assert!(
            error.contains("Could not exclusively lock Host data directory"),
            "{error}"
        );
        drop(lock);
        DataRoot::acquire(external.base()).unwrap();
    }

    #[test]
    fn rejects_non_directory_and_symlink_data_targets() {
        let temp = TempRoot::new("unsafe-root");
        fs::create_dir_all(temp.base()).unwrap();

        let file = temp.base().join("file");
        fs::write(&file, b"not a directory").unwrap();
        assert!(DataRoot::acquire(&file).is_err());

        let real = temp.base().join("real");
        fs::create_dir(&real).unwrap();
        let symlink = temp.base().join("link");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&real, &symlink).unwrap();
        #[cfg(unix)]
        assert!(DataRoot::acquire(&symlink).is_err());
    }

    #[test]
    fn rejects_symlink_and_nonregular_lock_and_database_targets() {
        let temp = TempRoot::new("unsafe-entries");
        fs::create_dir_all(temp.base()).unwrap();

        let root_with_lock_symlink = temp.base().join("lock-link");
        fs::create_dir(&root_with_lock_symlink).unwrap();
        let target = temp.base().join("target");
        fs::write(&target, b"target").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, root_with_lock_symlink.join(DATA_LOCK_FILE)).unwrap();
        #[cfg(unix)]
        assert!(DataRoot::acquire(&root_with_lock_symlink).is_err());

        let root_with_lock_dir = temp.base().join("lock-dir");
        fs::create_dir_all(root_with_lock_dir.join(DATA_LOCK_FILE)).unwrap();
        assert!(DataRoot::acquire(&root_with_lock_dir).is_err());

        let root_with_db_symlink = temp.base().join("db-link");
        fs::create_dir(&root_with_db_symlink).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, root_with_db_symlink.join(DATABASE_FILE)).unwrap();
        #[cfg(unix)]
        {
            assert!(DataRoot::acquire(&root_with_db_symlink).is_err());
            assert_eq!(fs::read(&target).unwrap(), b"target");
        }

        let root_with_db_dir = temp.base().join("db-dir");
        fs::create_dir_all(root_with_db_dir.join(DATABASE_FILE)).unwrap();
        assert!(DataRoot::acquire(&root_with_db_dir).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_non_utf8_data_directory_before_creating_it() {
        use std::os::unix::ffi::OsStrExt;
        let temp = TempRoot::new("utf8");
        fs::create_dir_all(temp.base()).unwrap();
        let path = temp.base().join(std::ffi::OsStr::from_bytes(b"data \xff"));
        let error = DataRoot::acquire(&path).err().unwrap().to_string();
        assert_eq!(
            error,
            "Host data directory must be valid UTF-8 for runtime sessions."
        );
        assert!(!path.exists());
    }

    #[test]
    fn dropping_guard_releases_lock_for_next_acquire() {
        let temp = TempRoot::new("drop");
        let requested = temp.base().join("data");
        let root = DataRoot::acquire(&requested).unwrap();
        drop(root);
        let root = DataRoot::acquire(&requested).unwrap();
        drop(root);
        let root = DataRoot::acquire(&requested).unwrap();
        assert_eq!(root.database().file_name().unwrap(), DATABASE_FILE);
    }
}
