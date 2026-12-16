use super::{disk, installation::Active, providers, registry::Record};
use sakti_runtime_contract::RunErrorCode as Code;
use std::{
    env, fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};
use tokio::process::Command;
pub(super) fn executable(p: &Path) -> bool {
    p.is_absolute() && fs::metadata(p).is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0)
}
pub(super) fn trusted(name: &str) -> Vec<PathBuf> {
    env::var_os("PATH")
        .map(|p| {
            env::split_paths(&p)
                .filter(|dir| {
                    dir.is_absolute()
                        && fs::metadata(dir).is_ok_and(|m| m.is_dir() && m.mode() & 0o022 == 0)
                })
                .map(|dir| dir.join(name))
                .filter(|p| executable(p))
                .collect()
        })
        .unwrap_or_default()
}
pub(super) fn candidates(root: &Path, r: &Record) -> Vec<PathBuf> {
    let key = r.key();
    let base = root.join("harnesses").join(key);
    let var = if key == "mistral-vibe" {
        "SAKTI_VIBE_ACP_BIN".into()
    } else {
        format!("SAKTI_{}_ACP_BIN", key.to_ascii_uppercase())
    };
    let mut v = Vec::new();
    if let Some(p) = env::var_os(var) {
        let p = PathBuf::from(p);
        if executable(&p) {
            v.push(p);
        }
    }
    if let Ok(active) = disk::read::<Active>(&base.join("active.json"), 16384)
        && let Some(p) = active.checked(&base, r)
    {
        v.push(p);
    }
    if key == "mistral-vibe" {
        v.push(base.join(&r.version).join(".venv/bin/vibe-acp"));
    }
    v.extend(trusted(r.command()));
    let mut seen = std::collections::BTreeSet::new();
    v.retain(|p| executable(p) && seen.insert(fs::canonicalize(p).unwrap_or_else(|_| p.clone())));
    v
}
pub(super) fn command(
    root: &Path,
    cwd: &Path,
    r: &Record,
    exe: &Path,
) -> Result<(Command, providers::Profile), Code> {
    let need_native = r.key() == "pi" && providers::pi::rpc_program().is_err();
    #[cfg(test)]
    let need_native = need_native && !providers::test_peer(exe);
    if need_native {
        return Err(Code::Unavailable);
    }
    let mut c = Command::new(exe);
    c.current_dir(cwd);
    #[cfg(test)]
    if providers::test_peer(exe) {
        c.env("SAKTI_TEST_PEER_VERSION", &r.version);
    }
    if let Some(b) = r.binary() {
        c.args(&b.args);
    }
    let profile = providers::environment(r.key(), &mut c, root)?;
    Ok((c, profile))
}
