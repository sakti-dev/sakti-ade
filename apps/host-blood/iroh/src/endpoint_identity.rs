//! Persistent local Iroh endpoint identity.
//!
//! The identity file is a fixed-size secret key in the data root. Creation is
//! atomic and durable, and existing files are validated without ever being
//! rewritten or removed, so a corrupt or unsafe identity fails startup instead
//! of silently rotating the endpoint ID.

use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process,
};

use anyhow::{Context, Result, bail, ensure};
use iroh::SecretKey;

use crate::bootstrap_contract::ENDPOINT_IDENTITY_FILE;

const IDENTITY_LEN: usize = 32;
const PRIVATE_FILE_MODE: u32 = 0o600;
const PRIVATE_DIR_MASK: u32 = 0o077;

/// Loads the endpoint identity from `root`, creating a fresh private one when
/// the identity file does not exist.
///
/// The caller must hold the data-root guard. Existing corrupt, non-regular,
/// linked, or insufficiently private files are rejected without modification.
pub(crate) fn load_or_create(root: &Path) -> Result<SecretKey> {
    let root_metadata = fs::symlink_metadata(root)
        .with_context(|| format!("inspect data root {}", root.display()))?;
    ensure!(
        root_metadata.file_type().is_dir(),
        "data root {} is not a directory",
        root.display()
    );
    let path = root.join(ENDPOINT_IDENTITY_FILE);
    match fs::symlink_metadata(&path) {
        Ok(metadata) => load_existing(&path, &metadata, root_metadata.uid()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            create_new(root, &path, root_metadata.uid())
        }
        Err(error) => {
            Err(error).with_context(|| format!("inspect endpoint identity {}", path.display()))
        }
    }
}

fn load_existing(path: &Path, metadata: &fs::Metadata, root_uid: u32) -> Result<SecretKey> {
    ensure!(
        metadata.file_type().is_file(),
        "endpoint identity {} is not a regular file",
        path.display()
    );
    ensure!(
        metadata.uid() == root_uid,
        "endpoint identity {} is not owned by the data-root owner",
        path.display()
    );
    ensure!(
        metadata.nlink() == 1,
        "endpoint identity {} has multiple links",
        path.display()
    );
    ensure!(
        metadata.permissions().mode() & PRIVATE_DIR_MASK == 0,
        "endpoint identity {} is not private (expected mode 0600)",
        path.display()
    );
    let file =
        File::open(path).with_context(|| format!("open endpoint identity {}", path.display()))?;
    let opened = file
        .metadata()
        .with_context(|| format!("inspect opened endpoint identity {}", path.display()))?;
    ensure!(
        opened.file_type().is_file()
            && opened.dev() == metadata.dev()
            && opened.ino() == metadata.ino()
            && opened.uid() == metadata.uid()
            && opened.nlink() == 1,
        "endpoint identity {} changed while it was being opened",
        path.display()
    );
    ensure!(
        opened.permissions().mode() & PRIVATE_DIR_MASK == 0,
        "endpoint identity {} is not private (expected mode 0600)",
        path.display()
    );
    let mut bytes = Vec::with_capacity(IDENTITY_LEN + 1);
    file.take(IDENTITY_LEN as u64 + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("read endpoint identity {}", path.display()))?;
    ensure!(
        bytes.len() == IDENTITY_LEN,
        "endpoint identity {} is corrupt: expected {IDENTITY_LEN} bytes, found {}",
        path.display(),
        if bytes.len() > IDENTITY_LEN {
            "more".to_string()
        } else {
            bytes.len().to_string()
        }
    );
    let bytes: [u8; IDENTITY_LEN] = bytes
        .try_into()
        .map_err(|_| anyhow::anyhow!("endpoint identity {} has invalid length", path.display()))?;
    Ok(SecretKey::from_bytes(&bytes))
}

fn create_new(root: &Path, path: &Path, root_uid: u32) -> Result<SecretKey> {
    let (mut file, temp_path) = create_temp(root)?;
    let key = SecretKey::generate();
    let prepared = file
        .write_all(&key.to_bytes())
        .with_context(|| format!("write endpoint identity {}", temp_path.display()))
        .and_then(|()| {
            file.sync_all()
                .with_context(|| format!("sync endpoint identity {}", temp_path.display()))
        });
    drop(file);
    if let Err(error) = prepared {
        let _ = fs::remove_file(&temp_path);
        return Err(error);
    }
    // The data-root guard serializes publishers. Rename leaves one name for
    // the identity even if the Host dies immediately after publication.
    let publish = match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => fs::rename(&temp_path, path)
            .with_context(|| format!("publish endpoint identity {}", path.display())),
        Ok(_) => Err(anyhow::anyhow!(
            "endpoint identity {} appeared during creation",
            path.display()
        )),
        Err(error) => {
            Err(error).with_context(|| format!("inspect endpoint identity {}", path.display()))
        }
    };
    if let Err(error) = publish {
        let _ = fs::remove_file(&temp_path);
        return Err(error);
    }
    sync_directory(root)?;
    let published = fs::symlink_metadata(path)
        .with_context(|| format!("inspect published endpoint identity {}", path.display()))?;
    ensure!(
        published.file_type().is_file()
            && published.uid() == root_uid
            && published.nlink() == 1
            && published.permissions().mode() & PRIVATE_DIR_MASK == 0,
        "published endpoint identity {} is unsafe",
        path.display()
    );
    Ok(key)
}

fn create_temp(root: &Path) -> Result<(File, PathBuf)> {
    let pid = process::id();
    for attempt in 0..16u32 {
        let temp_path = root.join(format!(".{ENDPOINT_IDENTITY_FILE}.tmp.{pid}.{attempt}"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(PRIVATE_FILE_MODE)
            .open(&temp_path)
        {
            Ok(file) => {
                file.set_permissions(fs::Permissions::from_mode(PRIVATE_FILE_MODE))
                    .with_context(|| {
                        format!("set private permissions on {}", temp_path.display())
                    })?;
                return Ok((file, temp_path));
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(error).with_context(|| {
                    format!("create temporary endpoint identity {}", temp_path.display())
                });
            }
        }
    }
    bail!(
        "could not create a temporary endpoint identity in {}",
        root.display()
    );
}

fn sync_directory(root: &Path) -> Result<()> {
    File::open(root)
        .with_context(|| format!("open data root {} for sync", root.display()))?
        .sync_all()
        .with_context(|| format!("sync data root {}", root.display()))
}

#[cfg(test)]
mod tests {
    use std::{
        os::unix::fs::{PermissionsExt, symlink},
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    use super::*;

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    struct TempRoot {
        path: PathBuf,
    }

    impl TempRoot {
        fn new() -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "sakti-endpoint-identity-{}-{nonce}-{id}",
                process::id()
            ));
            fs::create_dir(&path).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }

        fn identity(&self) -> PathBuf {
            self.path.join(ENDPOINT_IDENTITY_FILE)
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn creates_private_identity_and_reopens_same_id() {
        let root = TempRoot::new();
        let first = load_or_create(root.path()).unwrap();
        let identity = root.identity();
        let metadata = fs::symlink_metadata(&identity).unwrap();
        assert!(metadata.file_type().is_file());
        assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::metadata(&identity).unwrap().len(), IDENTITY_LEN as u64);
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);

        let before = fs::read(&identity).unwrap();
        let second = load_or_create(root.path()).unwrap();
        assert_eq!(first.public(), second.public());
        assert_eq!(first.to_bytes(), second.to_bytes());
        assert_eq!(fs::read(&identity).unwrap(), before);
    }

    #[test]
    fn independent_roots_have_different_ids() {
        let first = TempRoot::new();
        let second = TempRoot::new();
        let first_key = load_or_create(first.path()).unwrap();
        let second_key = load_or_create(second.path()).unwrap();
        assert_ne!(first_key.public(), second_key.public());
    }

    #[test]
    fn rejects_corrupt_identity_without_rewriting_it() {
        let root = TempRoot::new();
        let identity = root.identity();
        for contents in [
            Vec::new(),
            b"not a key".to_vec(),
            vec![0u8; IDENTITY_LEN - 1],
            vec![0u8; IDENTITY_LEN + 1],
        ] {
            fs::write(&identity, &contents).unwrap();
            fs::set_permissions(&identity, fs::Permissions::from_mode(0o600)).unwrap();
            let error = load_or_create(root.path()).unwrap_err();
            assert!(error.to_string().contains("corrupt"), "{error:#}");
            assert_eq!(fs::read(&identity).unwrap(), contents);
        }
    }

    #[test]
    fn rejects_unsafe_identity_targets_without_changing_them() {
        let root = TempRoot::new();
        let identity = root.identity();

        fs::create_dir(&identity).unwrap();
        let error = load_or_create(root.path()).unwrap_err();
        assert!(
            error.to_string().contains("not a regular file"),
            "{error:#}"
        );
        assert!(identity.is_dir());
        fs::remove_dir(&identity).unwrap();

        let target = root.path().join("target");
        let key = SecretKey::generate();
        fs::write(&target, key.to_bytes()).unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
        symlink(&target, &identity).unwrap();
        let error = load_or_create(root.path()).unwrap_err();
        assert!(
            error.to_string().contains("not a regular file"),
            "{error:#}"
        );
        assert!(
            fs::symlink_metadata(&identity)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        fs::remove_file(&identity).unwrap();

        fs::write(&identity, key.to_bytes()).unwrap();
        fs::set_permissions(&identity, fs::Permissions::from_mode(0o644)).unwrap();
        let error = load_or_create(root.path()).unwrap_err();
        assert!(error.to_string().contains("not private"), "{error:#}");
        assert_eq!(
            fs::metadata(&identity).unwrap().permissions().mode() & 0o777,
            0o644
        );
        fs::set_permissions(&identity, fs::Permissions::from_mode(0o600)).unwrap();

        let link = root.path().join("hard-link");
        fs::hard_link(&identity, &link).unwrap();
        let error = load_or_create(root.path()).unwrap_err();
        assert!(error.to_string().contains("multiple links"), "{error:#}");
        assert_eq!(fs::read(&identity).unwrap(), key.to_bytes());
    }
}
