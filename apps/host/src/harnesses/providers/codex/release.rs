//! Official full CLI packages (including Code Mode host and rg), not ACP or
//! npm launchers. Hashes: github.com/openai/codex/releases/expanded_assets/rust-v0.176.0
use super::{Active, E, Value, archive, cached, disk, download, launch, tool};
use std::{
    fs,
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
};
use tokio::{process::Command, sync::watch};

const VERSION: &str = "0.176.0";
const MAX_PACKAGE: u64 = 224 * 1024 * 1024;
const EXPANDED: u64 = 512 * 1024 * 1024;
pub(super) const ENTRY: &str = "runtime/bin/codex";
const BINARIES: [&str; 3] = ["bin/codex", "bin/codex-code-mode-host", "codex-path/rg"];

pub(crate) fn asset() -> Option<(&'static str, &'static str)> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some((
            "x86_64-unknown-linux-musl",
            "e8f305734e438d802d01acf23e05583025c0469b83816fb7012a26fb2bf83c1e",
        )),
        ("linux", "aarch64") => Some((
            "aarch64-unknown-linux-musl",
            "82936ea0fba969859d5e8f44573317f893891aa11d6ee7334116400d4f9b3807",
        )),
        _ => None,
    }
}

pub(super) fn checked(dir: &Path, receipt: &Active) -> Option<PathBuf> {
    let (target, digest) = asset()?;
    let runtime = dir.join("runtime");
    if receipt.npm_tree.is_some()
        || receipt.integrity != format!("sha256:{digest}")
        || runtime.canonicalize().ok()? != runtime
    {
        return None;
    }
    let manifest: Value = disk::read(&runtime.join("codex-package.json"), 65536).ok()?;
    if manifest["version"] != VERSION
        || manifest["target"] != target
        || manifest["entrypoint"] != BINARIES[0]
    {
        return None;
    }
    for bin in BINARIES {
        let path = runtime.join(bin);
        let m = fs::symlink_metadata(&path).ok()?;
        if !m.is_file()
            || m.nlink() != 1
            || m.mode() & 0o6022 != 0
            || !launch::executable(&path)
            || path.canonicalize().ok()? != path
        {
            return None;
        }
    }
    // The existing bounded tree digest covers every byte and path. This
    // native receipt seals the entire runtime, not just the entry point.
    (archive::npm_tree_sha(&runtime).ok()? == receipt.sha256).then(|| dir.join(ENTRY))
}

fn unpack(bytes: &[u8], dir: &Path) -> Result<(), E> {
    // Keep larger native-binary limits local; do not relax archive::LIMIT
    // for any other provider or allow links, duplicates or path escapes.
    let runtime = dir.join("runtime");
    disk::directory(&runtime).map_err(|_| E::StoreUnavailable)?;
    let gzip = flate2::read::GzDecoder::new(bytes);
    let mut archive = tar::Archive::new(gzip.take(EXPANDED + 8 * 1024 * 1024));
    let mut total = 0u64;
    let entries = archive.entries().map_err(|_| E::ExtractionFailed)?;
    for (i, entry) in entries.enumerate() {
        let entry = entry.map_err(|_| E::ExtractionFailed)?;
        let p = entry.path().map_err(|_| E::UnsafeArchive)?;
        let name = p.to_str().ok_or(E::UnsafeArchive)?;
        let kind = entry.header().entry_type();
        if i >= 8192
            || name.len() > 1024
            || name.contains(['\\', ':'])
            || name.chars().any(char::is_control)
            || p.components()
                .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
            || (!kind.is_dir() && !kind.is_file())
        {
            return Err(E::UnsafeArchive);
        }
        let dest = runtime.join(p.as_ref());
        if kind.is_dir() {
            disk::directory(&dest).map_err(|_| E::UnsafeArchive)?;
            continue;
        }
        let len = entry.size();
        total = total.checked_add(len).ok_or(E::UnsafeArchive)?;
        if total > EXPANDED || len > 384 * 1024 * 1024 {
            return Err(E::UnsafeArchive);
        }
        let mode = entry.header().mode().map_err(|_| E::UnsafeArchive)?;
        disk::directory(dest.parent().ok_or(E::UnsafeArchive)?).map_err(|_| E::UnsafeArchive)?;
        let mut out = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(if mode & 0o111 != 0 { 0o700 } else { 0o600 })
            .open(dest)
            .map_err(|_| E::UnsafeArchive)?;
        if io::copy(&mut entry.take(len + 1), &mut out).map_err(|_| E::ExtractionFailed)? != len {
            return Err(E::ExtractionFailed);
        }
        out.sync_all().map_err(|_| E::StoreUnavailable)?;
    }
    Ok(())
}

fn verified(bytes: &[u8], digest: &str) -> Result<(), E> {
    if archive::sha(bytes) != digest {
        return Err(E::ChecksumMismatch);
    }
    Ok(())
}

pub(super) async fn install(
    client: &reqwest::Client,
    dir: &Path,
    cache: &Path,
    stop: watch::Receiver<bool>,
) -> Result<String, E> {
    let (target, sha) = asset().ok_or(E::InvalidManifest)?;
    let path = cache.join(sha);
    let url = format!(
        "https://github.com/openai/codex/releases/download/rust-v{VERSION}/codex-package-{target}.tar.gz"
    );
    let bytes = match cached(&path, MAX_PACKAGE)? {
        Some(bytes) => bytes,
        None => download(client, &url, MAX_PACKAGE, stop).await?,
    };
    let output = dir.to_owned();
    tokio::task::spawn_blocking(move || {
        verified(&bytes, sha)?;
        disk::write(&path, &bytes).map_err(|_| E::StoreUnavailable)?;
        unpack(&bytes, &output)
    })
    .await
    .map_err(|_| E::ExtractionFailed)??;
    Ok(format!("sha256:{sha}"))
}

pub(super) async fn preflight(
    root: &Path,
    cwd: &Path,
    exe: &Path,
    stop: watch::Receiver<bool>,
) -> Result<(), E> {
    // No account import at install. Admission independently probes the
    // actual protocol and selected principal through the shared client.
    let mut cmd = Command::new(exe);
    cmd.env_clear()
        .env("HOME", cwd)
        .env("CODEX_HOME", cwd)
        .current_dir(cwd)
        .arg("--version");
    let bytes = tool(root, cmd, stop).await?;
    if std::str::from_utf8(&bytes)
        .ok()
        .and_then(|s| s.split_whitespace().last())
        != Some(VERSION)
    {
        return Err(E::PreflightFailed);
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn fixture(dir: &Path) -> String {
    use std::os::unix::fs::PermissionsExt;
    let (target, digest) = asset().unwrap();
    let runtime = dir.join("runtime");
    disk::json(
        &runtime.join("codex-package.json"),
        &serde_json::json!({
            "version":VERSION, "target":target, "entrypoint":BINARIES[0]
        }),
    )
    .unwrap();
    for helper in &BINARIES[1..] {
        let path = runtime.join(helper);
        disk::write(&path, b"fixture-only").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    format!("sha256:{digest}")
}

#[test]
fn corrupt_native_bytes_fail_before_extraction() {
    if let Some((_, sha)) = asset() {
        assert!(matches!(
            verified(b"fixture", sha),
            Err(E::ChecksumMismatch)
        ));
    }
}
