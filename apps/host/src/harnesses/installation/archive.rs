use sakti_protocol::AgentInstallError as E;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Cursor, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Component, Path, PathBuf},
};
pub(super) const LIMIT: u64 = 192 * 1024 * 1024;
const EXPANDED: u64 = 512 * 1024 * 1024;
pub(in super::super) fn sha(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
pub(in super::super) fn file_sha(path: &Path) -> Result<String, E> {
    let f = fs::File::open(path).map_err(|_| E::InvalidManifest)?;
    if !f.metadata().is_ok_and(|m| m.is_file() && m.len() <= LIMIT) {
        return Err(E::InvalidManifest);
    }
    let mut h = Sha256::new();
    if io::copy(&mut f.take(LIMIT + 1), &mut h).map_err(|_| E::InvalidManifest)? > LIMIT {
        return Err(E::InvalidManifest);
    }
    Ok(format!("{:x}", h.finalize()))
}
fn target(base: &Path, p: &Path) -> Result<PathBuf, E> {
    let text = p.to_str().ok_or(E::UnsafeArchive)?;
    if p.as_os_str().len() > 1024
        || text.contains(['\\', ':'])
        || text.chars().any(char::is_control)
    {
        return Err(E::UnsafeArchive);
    }
    let mut dest = base.to_owned();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::Normal(s) => dest.push(s),
            _ => return Err(E::UnsafeArchive),
        }
    }
    Ok(dest)
}
fn copy(
    base: &Path,
    path: &Path,
    kind: bool,
    mode: u32,
    size: u64,
    data: impl Read,
    sum: &mut u64,
) -> Result<(), E> {
    let dest = target(base, path)?;
    if !kind && dest == base {
        return Err(E::UnsafeArchive);
    }
    if kind {
        return super::disk::directory(&dest).map_err(|_| E::UnsafeArchive);
    }
    *sum = sum.checked_add(size).ok_or(E::UnsafeArchive)?;
    if *sum > EXPANDED || size > LIMIT {
        return Err(E::UnsafeArchive);
    }
    super::disk::directory(dest.parent().ok_or(E::UnsafeArchive)?).map_err(|_| E::UnsafeArchive)?;
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(if mode & 0o111 != 0 { 0o700 } else { 0o600 })
        .open(dest)
        .map_err(|_| E::UnsafeArchive)?;
    let copied = io::copy(&mut data.take(size + 1), &mut out).map_err(|_| E::ExtractionFailed)?;
    if copied != size {
        return Err(E::ExtractionFailed);
    }
    out.flush().map_err(|_| E::ExtractionFailed)
}
pub(in super::super) fn extract(bytes: &[u8], format: &str, base: &Path) -> Result<(), E> {
    let mut sum = 0;
    if format.ends_with(".tar.gz") || format.ends_with(".tgz") {
        let gz = flate2::read::GzDecoder::new(bytes);
        let mut archive = tar::Archive::new(gz.take(EXPANDED + 8 * 1024 * 1024));
        for (i, e) in archive
            .entries()
            .map_err(|_| E::ExtractionFailed)?
            .enumerate()
        {
            if i >= 8192 {
                return Err(E::UnsafeArchive);
            }
            let entry = e.map_err(|_| E::ExtractionFailed)?;
            let p = entry.path().map_err(|_| E::UnsafeArchive)?.into_owned();
            let kind = entry.header().entry_type();
            if !kind.is_file() && !kind.is_dir() {
                return Err(E::UnsafeArchive);
            }
            let mode = entry.header().mode().map_err(|_| E::UnsafeArchive)?;
            let size = entry.size();
            copy(base, &p, kind.is_dir(), mode, size, entry, &mut sum)?;
        }
    } else if format.ends_with(".zip") {
        let mut archive =
            zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| E::ExtractionFailed)?;
        if archive.len() > 8192 {
            return Err(E::UnsafeArchive);
        }
        for i in 0..archive.len() {
            let file = archive.by_index(i).map_err(|_| E::UnsafeArchive)?;
            let path = file.enclosed_name().ok_or(E::UnsafeArchive)?.to_owned();
            let mode = file.unix_mode().unwrap_or(0);
            if !matches!(mode & 0o170000, 0 | 0o040000 | 0o100000) {
                return Err(E::UnsafeArchive);
            }
            // Also reject traversal that was normalized away by enclosed_name.
            target(base, Path::new(file.name()))?;
            let dir = file.is_dir();
            let size = file.size();
            copy(base, &path, dir, mode, size, file, &mut sum)?;
        }
    } else {
        return Err(E::InvalidManifest);
    }
    Ok(())
}

pub(super) fn validate_package(bytes: &[u8], entry_limit: u64) -> Result<(), E> {
    let gzip = flate2::read::GzDecoder::new(bytes);
    let mut a = tar::Archive::new(gzip.take(EXPANDED + 8 * 1024 * 1024));
    let mut sum = 0u64;
    let mut paths = std::collections::BTreeSet::new();
    for (i, entry) in a.entries().map_err(|_| E::UnsafeArchive)?.enumerate() {
        if i >= 8192 {
            return Err(E::UnsafeArchive);
        }
        let mut entry = entry.map_err(|_| E::UnsafeArchive)?;
        let p = entry.path().map_err(|_| E::UnsafeArchive)?.into_owned();
        let path = target(Path::new("/package-check"), &p)?;
        if !path.starts_with("/package-check/package") || !paths.insert(path) {
            return Err(E::UnsafeArchive);
        }
        let kind = entry.header().entry_type();
        if !kind.is_file() && !kind.is_dir() {
            return Err(E::UnsafeArchive);
        }
        sum = sum.checked_add(entry.size()).ok_or(E::UnsafeArchive)?;
        if entry.size() > entry_limit || sum > EXPANDED {
            return Err(E::UnsafeArchive);
        }
        let copied = io::copy(&mut entry, &mut io::sink()).map_err(|_| E::ExtractionFailed)?;
        if copied != entry.size() {
            return Err(E::ExtractionFailed);
        }
    }
    if paths.is_empty() {
        return Err(E::InvalidManifest);
    }
    Ok(())
}

/// Fingerprint the installed npm prefix, including files loaded *by* the CLI.
/// A valid .bin symlink alone does not establish that its bridge still honors
/// the audited native-command override. Never follow a package link outside it.
pub(in super::super) fn npm_tree_sha(dir: &Path) -> Result<String, E> {
    use std::os::unix::ffi::OsStrExt;
    let root = dir.canonicalize().map_err(|_| E::InvalidManifest)?;
    let mut sum = 0u64;
    let mut count = 0usize;
    let mut digest = Sha256::new();
    let mut todo = vec![root.clone()];
    while let Some(path) = todo.pop() {
        let rel = path
            .strip_prefix(&root)
            .map_err(|_| E::InvalidManifest)?
            .as_os_str()
            .as_bytes();
        if rel.len() > 2048 || count >= 65536 {
            return Err(E::InvalidManifest);
        }
        count += 1;
        digest.update((rel.len() as u64).to_le_bytes());
        digest.update(rel);
        let m = fs::symlink_metadata(&path).map_err(|_| E::InvalidManifest)?;
        if m.is_symlink() {
            let target = fs::read_link(&path).map_err(|_| E::InvalidManifest)?;
            if !path.canonicalize().is_ok_and(|p| p.starts_with(&root)) {
                return Err(E::InvalidManifest);
            }
            digest.update(b"L");
            let s = target.as_os_str().as_bytes();
            digest.update((s.len() as u64).to_le_bytes());
            digest.update(s);
        } else if m.is_dir() {
            digest.update(b"D");
            let mut children = Vec::new();
            for entry in fs::read_dir(path).map_err(|_| E::InvalidManifest)? {
                if children.len() + todo.len() + count >= 65536 {
                    return Err(E::InvalidManifest);
                }
                children.push(entry.map_err(|_| E::InvalidManifest)?.path());
            }
            children.sort_unstable_by(|a, b| b.cmp(a));
            todo.extend(children);
        } else if m.is_file() {
            sum = sum
                .checked_add(m.len())
                .filter(|n| *n <= 768 * 1024 * 1024)
                .ok_or(E::InvalidManifest)?;
            digest.update(b"F");
            digest.update(m.len().to_le_bytes());
            let file = fs::File::open(path).map_err(|_| E::InvalidManifest)?;
            if io::copy(&mut file.take(m.len() + 1), &mut digest).map_err(|_| E::InvalidManifest)?
                != m.len()
            {
                return Err(E::InvalidManifest);
            }
        } else {
            return Err(E::InvalidManifest);
        }
    }
    Ok(format!("{:x}", digest.finalize()))
}
