#[path = "../providers/codex/release.rs"]
pub(super) mod codex_release;

pub(super) mod archive;

use super::{
    Harnesses, disk, launch,
    process::Tree,
    registry::{self, Record},
    session, turn,
};
use sakti_protocol::{
    AgentInstallError as E, AgentInstallState as State, AgentInstallation as Status,
    InstallAgentRequest,
};
use sakti_runtime_contract::RunErrorCode;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{io::AsyncReadExt, sync::watch, time::timeout};
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
pub(super) struct Active {
    op: String,
    version: String,
    relative: String,
    sha256: String,
    integrity: String,
    npm_tree: Option<String>,
}
impl Active {
    pub(super) fn checked(&self, base: &Path, r: &Record) -> Option<PathBuf> {
        if self.version.is_empty() || self.integrity.is_empty() {
            return None;
        }
        let expected = relative(r);
        if self.relative != expected {
            return None;
        }
        let op = Uuid::parse_str(&self.op).ok()?;
        if op.get_version_num() != 4
            || op.get_variant() != uuid::Variant::RFC4122
            || op.to_string() != self.op
        {
            return None;
        }
        let dir = base.join("versions").join(op.to_string());
        if r.key() == "codex" {
            return if self.version == r.version {
                codex_release::checked(&dir, self)
            } else {
                None
            };
        }
        let path = dir.join(&self.relative);
        // npm creates a relative .bin symlink; verify the real file never escapes the immutable prefix.
        let real = path.canonicalize().ok()?;
        if r.distribution.npx.is_some()
            && self.npm_tree.as_deref()
                != Some(
                    archive::npm_tree_sha(&dir.join("node_modules"))
                        .ok()?
                        .as_str(),
                )
        {
            return None;
        }
        if !real.starts_with(dir.canonicalize().ok()?)
            || !launch::executable(&real)
            || archive::file_sha(&real).ok()? != self.sha256
        {
            return None;
        }
        Some(path)
    }
}
fn relative(r: &Record) -> String {
    if r.key() == "codex" {
        codex_release::ENTRY.into()
    } else if r.key() == "mistral-vibe" {
        ".venv/bin/vibe-acp".into()
    } else if r.distribution.npx.is_some() {
        format!("node_modules/.bin/{}", r.command())
    } else {
        r.command().into()
    }
}
#[derive(Default, Serialize, Deserialize)]
struct Ledger {
    by_id: BTreeMap<String, Status>,
    latest: BTreeMap<String, String>,
}
fn file(root: &Path) -> PathBuf {
    root.join("harnesses/operations.json")
}
fn ledger(root: &Path) -> Result<Ledger, String> {
    match disk::read(&file(root), 32 * 1024 * 1024) {
        Ok(l) => Ok(l),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Ledger::default()),
        _ => Err("store_unavailable".into()),
    }
}
fn save(root: &Path, l: &Ledger) -> Result<(), String> {
    let bytes = serde_json::to_vec(l).map_err(|_| "store_unavailable")?;
    if bytes.len() > 32 * 1024 * 1024 {
        return Err("store_unavailable".into());
    }
    disk::write(&file(root), &bytes).map_err(|_| "store_unavailable".into())
}
pub(super) fn recover(root: &Path) -> Result<(), String> {
    let mut l = ledger(root)?;
    let mut changed = false;
    for s in l
        .by_id
        .values_mut()
        .filter(|s| s.state == State::Installing)
    {
        let r = registry::get(&s.agent_id).ok_or("store_unavailable")?;
        let base = root.join("harnesses").join(r.key());
        if let Ok(a) = disk::read::<Active>(&base.join("active.json"), 16384)
            && s.request_id.as_deref() == Some(a.op.as_str())
            && a.checked(&base, r).is_some()
        {
            s.state = State::Installed;
            s.active_version = Some(a.version);
            s.error_code = None;
        } else {
            s.state = State::Failed;
            s.error_code = Some(E::Interrupted);
        }
        changed = true;
    }
    if changed {
        save(root, &l)?;
    }
    Ok(())
}
fn blank(r: &Record) -> Status {
    Status {
        agent_id: r.key().into(),
        requested_version: r.version.clone(),
        request_id: None,
        active_version: None,
        state: if !cfg!(target_os = "linux")
            || r.key() == "codex" && codex_release::asset().is_none()
            || r.binary().is_none() && r.distribution.npx.is_none()
        {
            State::UnsupportedPlatform
        } else {
            State::NotInstalled
        },
        error_code: None,
    }
}
impl Harnesses {
    pub(super) async fn status(&self, r: &Record) -> Result<Status, String> {
        let _lock = self.0.mutation.lock().await;
        let l = ledger(&self.0.root)?;
        let mut s = l
            .latest
            .get(r.key())
            .and_then(|id| l.by_id.get(id))
            .cloned()
            .unwrap_or_else(|| blank(r));
        if s.active_version.is_some() {
            let base = self.0.root.join("harnesses").join(r.key());
            if !disk::read::<Active>(&base.join("active.json"), 16384)
                .ok()
                .is_some_and(|a| a.checked(&base, r).is_some())
            {
                s.active_version = None;
                if s.state == State::Installed {
                    s.state = State::Failed;
                    s.error_code = Some(E::InvalidManifest);
                }
            }
        }
        Ok(s)
    }
    pub(super) async fn install(
        &self,
        r: &'static Record,
        req: InstallAgentRequest,
    ) -> Result<(bool, Status), String> {
        let _lock = self.0.mutation.lock().await;
        let root = &self.0.root;
        let mut l = ledger(root)?;
        let id = Uuid::parse_str(&req.request_id)
            .ok()
            .filter(|id| {
                id.get_version_num() == 4
                    && id.get_variant() == uuid::Variant::RFC4122
                    && req.request_id.len() == 36
            })
            .ok_or("invalid_request")?
            .to_string();
        if let Some(old) = l.by_id.get(&id) {
            return if old.agent_id == r.key() && old.requested_version == req.expected_version {
                Ok((false, old.clone()))
            } else {
                Err("request_id_conflict".into())
            };
        }
        if req.expected_version != r.version {
            return Err("registry_version_conflict".into());
        }
        if r.key() == "pi" {
            // Keep existing receipts replayable. Native Pi setup uses the
            // user's CLI and must never download the retired ACP bridge.
            return Err("unsupported_platform".into());
        }
        let mut s = blank(r);
        if s.state == State::UnsupportedPlatform {
            return Err("unsupported_platform".into());
        }
        if let Some(last) = l.latest.get(r.key()).and_then(|id| l.by_id.get(id)) {
            if last.state == State::Installing {
                return Err("installation_in_progress".into());
            }
            s.active_version = last.active_version.clone();
        }
        let lease = self.lease().map_err(|_| "store_unavailable")?;
        s.state = State::Installing;
        s.request_id = Some(id.clone());
        l.latest.insert(r.key().into(), id.clone());
        l.by_id.insert(id.clone(), s.clone());
        save(root, &l)?;
        let h = self.clone();
        tokio::spawn(async move {
            let _lease = lease;
            let result = prepare(&h, r, &id).await;
            let _guard = h.0.mutation.lock().await;
            let Ok(mut l) = ledger(&h.0.root) else {
                return;
            };
            let Some(status) = l.by_id.get_mut(&id) else {
                return;
            };
            match result {
                Ok(active) => {
                    let base = h.0.root.join("harnesses").join(r.key());
                    if disk::json(&base.join("active.json"), &active).is_ok() {
                        status.active_version = Some(active.version);
                        status.state = State::Installed;
                        status.error_code = None;
                    } else {
                        status.state = State::Failed;
                        status.error_code = Some(E::StoreUnavailable);
                    }
                }
                Err(e) => {
                    status.state = State::Failed;
                    status.error_code = Some(e);
                }
            }
            let _ = save(&h.0.root, &l);
        });
        Ok((true, s))
    }
}
async fn tool(
    root: &Path,
    cmd: tokio::process::Command,
    stop: watch::Receiver<bool>,
) -> Result<Vec<u8>, E> {
    if *stop.borrow() {
        return Err(E::Interrupted);
    }
    let mut tree = Tree::managed(cmd, root, None).map_err(|_| E::UnavailableToolchain)?;
    drop(tree.child.stdin.take());
    let mut stdout = tree.child.stdout.take().ok_or(E::UnavailableToolchain)?;
    let run = async {
        let mut bytes = Vec::new();
        (&mut stdout)
            .take(1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| E::PreflightFailed)?;
        if bytes.len() > 1024 * 1024
            || !tree
                .child
                .wait()
                .await
                .map_err(|_| E::PreflightFailed)?
                .success()
        {
            return Err(E::PreflightFailed);
        }
        Ok(bytes)
    };
    let result = tokio::select! {biased;_=turn::stopped(stop)=>Err(E::Interrupted),r=timeout(Duration::from_secs(180),run)=>r.unwrap_or(Err(E::PreflightFailed))};
    tree.reap().await.map_err(|_| E::PreflightFailed)?;
    result
}
fn tool_cmd(name: &str, cwd: &Path) -> Result<tokio::process::Command, E> {
    let p = launch::trusted(name)
        .into_iter()
        .next()
        .ok_or(E::UnavailableToolchain)?;
    let mut c = tokio::process::Command::new(p);
    c.current_dir(cwd);
    // Do not inherit user-controlled npm/uv config URLs, spawn hooks or Node preload modules.
    c.env_clear();
    for key in [
        "PATH",
        "HOME",
        "LANG",
        "LC_ALL",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "TMPDIR",
    ] {
        if let Some(v) = std::env::var_os(key) {
            c.env(key, v);
        }
    }
    c.env("NPM_CONFIG_USERCONFIG", "/dev/null")
        // npm rejects loading the same path as both global and user config.
        .env(
            "NPM_CONFIG_GLOBALCONFIG",
            cwd.join(".sakti-npm-globalconfig"),
        )
        .env("NPM_CONFIG_REGISTRY", "https://registry.npmjs.org/")
        .env("UV_NO_CONFIG", "1")
        .env("UV_NO_PROGRESS", "1");
    Ok(c)
}
async fn download(
    client: &reqwest::Client,
    url: &str,
    max: u64,
    stop: watch::Receiver<bool>,
) -> Result<Vec<u8>, E> {
    let get = async {
        let mut rsp = client
            .get(url)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|_| E::DownloadFailed)?;
        if rsp.content_length().is_some_and(|n| n > max) {
            return Err(E::DownloadFailed);
        }
        let mut data = Vec::new();
        while let Some(chunk) = rsp.chunk().await.map_err(|_| E::DownloadFailed)? {
            if data.len() as u64 + chunk.len() as u64 > max {
                return Err(E::DownloadFailed);
            }
            data.extend_from_slice(&chunk);
        }
        Ok(data)
    };
    tokio::select! {biased;_=turn::stopped(stop)=>Err(E::Interrupted),v=get=>v}
}
fn cached(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, E> {
    use std::os::unix::fs::OpenOptionsExt;
    match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
    {
        Ok(f) => {
            if !f.metadata().is_ok_and(|m| m.is_file() && m.len() <= limit) {
                return Err(E::InvalidManifest);
            }
            let mut bytes = Vec::new();
            f.take(limit + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| E::DownloadFailed)?;
            if bytes.len() as u64 > limit {
                return Err(E::InvalidManifest);
            }
            Ok(Some(bytes))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(E::StoreUnavailable),
    }
}
async fn prepare(h: &Harnesses, r: &Record, id: &str) -> Result<Active, E> {
    let base = h.0.root.join("harnesses").join(r.key());
    let dir = base.join("versions").join(id);
    disk::directory(&dir).map_err(|_| E::StoreUnavailable)?;
    let cache = base.join("cache");
    disk::directory(&cache).map_err(|_| E::StoreUnavailable)?;
    let stop = h.0.stop.subscribe();
    let codex = r.key() == "codex";
    let client = reqwest::Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(30))
        .read_timeout(Duration::from_secs(60))
        .timeout(Duration::from_secs(if codex { 300 } else { 90 }))
        .redirect(reqwest::redirect::Policy::limited(3))
        .build()
        .map_err(|_| E::DownloadFailed)?;
    let integrity = if codex {
        codex_release::install(&client, &dir, &cache, stop.clone()).await?
    } else if let Some(pkg) = &r.distribution.npx {
        if r.key() == "pi" {
            let mut c = tool_cmd("pi", &dir).map_err(|_| E::PrerequisiteMissing)?;
            c.arg("--version");
            let v = tool(&h.0.root, c, stop.clone())
                .await
                .map_err(|_| E::PrerequisiteMissing)?;
            let v = std::str::from_utf8(&v)
                .unwrap_or("")
                .trim()
                .trim_start_matches('v');
            let mut parts = v.split('.');
            let major = parts
                .next()
                .and_then(|x| x.parse::<u32>().ok())
                .ok_or(E::PrerequisiteMissing)?;
            let minor = parts
                .next()
                .and_then(|x| x.parse::<u32>().ok())
                .ok_or(E::PrerequisiteMissing)?;
            if major == 0 && minor < 99 {
                return Err(E::PrerequisiteMissing);
            }
        }
        let (name, version) = pkg.package.rsplit_once('@').ok_or(E::InvalidManifest)?;
        if version != r.version {
            return Err(E::InvalidManifest);
        }
        let f = cache.join(format!("{}.npm.json", r.version));
        let bytes = match cached(&f, 1024 * 1024)? {
            Some(v) => v,
            None => {
                download(
                    &client,
                    &format!("https://registry.npmjs.org/{name}/{version}"),
                    1024 * 1024,
                    stop.clone(),
                )
                .await?
            }
        };
        let meta: Value = serde_json::from_slice(&bytes).map_err(|_| E::InvalidManifest)?;
        let sri = meta["dist"]["integrity"]
            .as_str()
            .filter(|s| s.starts_with("sha512-") && s.len() == 95)
            .ok_or(E::InvalidManifest)?;
        if meta["name"] != name || meta["version"] != version {
            return Err(E::InvalidManifest);
        }
        disk::write(&f, &bytes).map_err(|_| E::StoreUnavailable)?;
        let package = serde_json::json!({
            "name": "sakti-managed", "version": "0.0.0", "private": true,
            "dependencies": {(name):version}
        });
        let lock_name = format!("{version}.lock.json");
        disk::json(&dir.join("package.json"), &package).map_err(|_| E::StoreUnavailable)?;
        let cache_dir = cache.join("npm");
        let lockfile = cache.join(lock_name);
        if let Some(bytes) = cached(&lockfile, 8 * 1024 * 1024)? {
            disk::write(&dir.join("package-lock.json"), &bytes).map_err(|_| E::StoreUnavailable)?;
        } else {
            let mut c = tool_cmd("npm", &dir)?;
            c.args([
                "install",
                "--package-lock-only",
                "--ignore-scripts",
                "--no-audit",
                "--no-fund",
                "--prefer-offline",
                "--cache",
            ])
            .arg(&cache_dir);
            tool(&h.0.root, c, stop.clone()).await?;
        }
        let lock: Value = disk::read(&dir.join("package-lock.json"), 8 * 1024 * 1024)
            .map_err(|_| E::InvalidManifest)?;
        let packages = lock["packages"]
            .as_object()
            .filter(|p| p.len() <= 2048)
            .ok_or(E::InvalidManifest)?;
        let top = packages
            .get(&format!("node_modules/{name}"))
            .ok_or(E::InvalidManifest)?;
        if top["version"] != version || top["integrity"] != sri {
            return Err(E::ChecksumMismatch);
        }
        for (key, p) in packages {
            if key.is_empty() {
                continue;
            }
            let url = p["resolved"]
                .as_str()
                .and_then(|s| reqwest::Url::parse(s).ok())
                .ok_or(E::InvalidManifest)?;
            if url.scheme() != "https"
                || url.host_str() != Some("registry.npmjs.org")
                || !p["integrity"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("sha512-") && s.len() == 95)
            {
                return Err(E::InvalidManifest);
            }
        }
        disk::json(&lockfile, &lock).map_err(|_| E::StoreUnavailable)?;
        // Stage all pinned tarballs through our bounded HTTPS reader. npm ci has
        // no network access requirement; its resolved URLs are local verified bytes.
        let mut local_lock = lock.clone();
        let mut used = 0u64;
        for (key, p) in local_lock["packages"]
            .as_object_mut()
            .ok_or(E::InvalidManifest)?
        {
            if key.is_empty() {
                continue;
            }
            // Skip optional platform packages npm would never materialize here.
            let os = if cfg!(target_os = "macos") {
                "darwin"
            } else {
                std::env::consts::OS
            };
            let arch = match std::env::consts::ARCH {
                "x86_64" => "x64",
                "aarch64" => "arm64",
                s => s,
            };
            if p["optional"] == true
                && (not_platform(&p["os"], os) || not_platform(&p["cpu"], arch))
            {
                continue;
            }
            let url = p["resolved"].as_str().ok_or(E::InvalidManifest)?;
            let checksum = p["integrity"].as_str().ok_or(E::InvalidManifest)?;
            let dst = cache.join(format!("{}.tgz", archive::sha(checksum.as_bytes())));
            let bytes = match cached(&dst, archive::LIMIT)? {
                Some(b) => b,
                None => download(&client, url, archive::LIMIT, stop.clone()).await?,
            };
            used += bytes.len() as u64;
            if used > 512 * 1024 * 1024 {
                return Err(E::InvalidManifest);
            }
            if sha512_sri(&bytes) != checksum {
                return Err(E::ChecksumMismatch);
            }
            // Reject links, devices and escaping names before giving an external
            // package manager the verified tarball, including for offline cache hits.
            archive::validate_package(&bytes, archive::LIMIT)?;
            disk::write(&dst, &bytes).map_err(|_| E::StoreUnavailable)?;
            p["resolved"] = Value::String(
                reqwest::Url::from_file_path(dst)
                    .map_err(|_| E::InvalidManifest)?
                    .to_string(),
            );
        }
        disk::json(&dir.join("package-lock.json"), &local_lock).map_err(|_| E::StoreUnavailable)?;
        let mut c = tool_cmd("npm", &dir)?;
        c.args([
            "ci",
            "--offline",
            "--ignore-scripts",
            "--no-audit",
            "--no-fund",
            "--cache",
        ])
        .arg(cache_dir);
        tool(&h.0.root, c, stop.clone()).await?;
        sri.to_owned()
    } else if r.key() == "mistral-vibe" {
        let venv = dir.join(".venv");
        let mut c = tool_cmd("uv", &dir)?;
        c.args(["venv", "--no-python-downloads", "--python", "3.12"])
            .arg(&venv);
        tool(&h.0.root, c, stop.clone()).await?;
        let py = venv.join("bin/python");
        // The Vibe 3.2.1 release requires ACP 1.0.0. Some system packages
        // relax this dependency and ship an ACP API Vibe cannot import.
        const VIBE_ACP_REQUIREMENT: &str = "agent-client-protocol==1.0.0";
        // Resolve the requirements to wheel hashes and reuse the lock offline.
        let lock = cache.join(format!(
            "{}-{}.requirements.txt",
            std::env::consts::ARCH,
            r.version
        ));
        let input = dir.join("requirements.in");
        let requirement = format!("mistral-vibe=={}", r.version);
        disk::write(
            &input,
            format!("{requirement}\n{VIBE_ACP_REQUIREMENT}\n").as_bytes(),
        )
        .map_err(|_| E::StoreUnavailable)?;
        let resolved = dir.join("requirements.txt");
        if let Some(bytes) = cached(&lock, 4 * 1024 * 1024)?
            && std::str::from_utf8(&bytes).is_ok_and(|text| {
                text.lines()
                    .any(|line| line.split_ascii_whitespace().next() == Some(VIBE_ACP_REQUIREMENT))
            })
        {
            disk::write(&resolved, &bytes).map_err(|_| E::StoreUnavailable)?;
        } else {
            let mut c = tool_cmd("uv", &dir)?;
            c.args([
                "pip",
                "compile",
                "--only-binary",
                ":all:",
                "--generate-hashes",
                "--python",
            ])
            .arg(&py)
            .arg(&input)
            .arg("-o")
            .arg(&resolved)
            .arg("--cache-dir")
            .arg(cache.join("uv"));
            tool(&h.0.root, c, stop.clone()).await?;
        }
        let bytes = cached(&resolved, 4 * 1024 * 1024)?.ok_or(E::InvalidManifest)?;
        let text = std::str::from_utf8(&bytes).map_err(|_| E::InvalidManifest)?;
        if ![requirement.as_str(), VIBE_ACP_REQUIREMENT]
            .iter()
            .all(|requirement| {
                text.lines()
                    .any(|line| line.split_ascii_whitespace().next() == Some(*requirement))
            })
            || !text.contains("--hash=sha256:")
        {
            return Err(E::InvalidManifest);
        }
        disk::write(&lock, &bytes).map_err(|_| E::StoreUnavailable)?;
        let mut c = tool_cmd("uv", &dir)?;
        c.args([
            "pip",
            "install",
            "--only-binary",
            ":all:",
            "--require-hashes",
            "--python",
        ])
        .arg(&py)
        .arg("-r")
        .arg(&resolved)
        .arg("--cache-dir")
        .arg(cache.join("uv"));
        tool(&h.0.root, c, stop.clone()).await?;
        format!("requirements-sha256:{}", archive::sha(&bytes))
    } else {
        let b = r.binary().ok_or(E::InvalidManifest)?;
        let path = cache.join(&b.sha256);
        let bytes = match cached(&path, archive::LIMIT)? {
            Some(bytes) => bytes,
            None => download(&client, &b.archive, archive::LIMIT, stop.clone()).await?,
        };
        if archive::sha(&bytes) != b.sha256 {
            return Err(E::ChecksumMismatch);
        }
        disk::write(&path, &bytes).map_err(|_| E::StoreUnavailable)?;
        let output = dir.clone();
        let format = b.archive.clone();
        tokio::task::spawn_blocking(move || archive::extract(&bytes, &format, &output))
            .await
            .map_err(|_| E::ExtractionFailed)??;
        format!("sha256:{}", b.sha256)
    };
    let rel = relative(r);
    let exe = dir.join(&rel);
    let active = Active {
        op: id.to_owned(),
        version: r.version.clone(),
        relative: rel,
        sha256: if codex {
            archive::npm_tree_sha(&dir.join("runtime"))?
        } else {
            archive::file_sha(&exe)?
        },
        integrity,
        npm_tree: if !codex && r.distribution.npx.is_some() {
            Some(archive::npm_tree_sha(&dir.join("node_modules"))?)
        } else {
            None
        },
    };
    if active.checked(&base, r).is_none() {
        return Err(E::InvalidManifest);
    }
    let cwd = h.workspace().map_err(|_| E::PreflightFailed)?;
    if codex {
        codex_release::preflight(&h.0.root, &cwd, &exe, stop).await?;
        disk::json(&dir.join("receipt.json"), &active).map_err(|_| E::StoreUnavailable)?;
        return Ok(active);
    }
    // The staged install was just checked. Pi needs its no-tools wrapper
    // during preflight, before there is an active receipt to read.
    match session::exchange_inner(
        &h.0.root,
        &cwd,
        r,
        &exe,
        None,
        stop.clone(),
        stop,
        None,
        None,
        Some(&active),
    )
    .await
    {
        Ok(_) => {}
        Err(f)
            if matches!(
                f.code,
                RunErrorCode::AuthRequired | RunErrorCode::PolicyUnsupported
            ) => {}
        Err(f) if f.code == RunErrorCode::Cancelled => return Err(E::Interrupted),
        Err(f) => {
            tracing::debug!(event = "agent_install_preflight_failed", agent = r.key(), code = ?f.code);
            return Err(E::PreflightFailed);
        }
    }
    disk::json(&dir.join("receipt.json"), &active).map_err(|_| E::StoreUnavailable)?;
    Ok(active)
}

fn not_platform(values: &Value, host: &str) -> bool {
    let Some(list) = values.as_array() else {
        return false;
    };
    list.iter()
        .any(|v| v.as_str().and_then(|s| s.strip_prefix('!')) == Some(host))
        || (list
            .iter()
            .any(|v| v.as_str().is_some_and(|s| !s.starts_with('!')))
            && !list
                .iter()
                .any(|v| v.as_str() == Some(host) || v.as_str() == Some("any")))
}
fn sha512_sri(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha512};
    const B: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let d = Sha512::digest(bytes);
    let mut out = String::from("sha512-");
    for c in d.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= c.len() {
                B[((n >> (18 - i * 6)) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}
