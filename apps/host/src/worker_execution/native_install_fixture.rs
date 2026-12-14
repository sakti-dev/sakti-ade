//! Synthetic distributions for offline tests; no network, credentials,
//! real package or change to the production launch resolver.
use super::super::{archive, disk, registry};
use serde_json::json;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
};

pub(crate) fn install(root: &Path, agent: &str) {
    install_with_peer(root, agent, include_bytes!("native_peer.py"));
}

pub(crate) fn install_with_peer(root: &Path, agent: &str, peer: &[u8]) {
    let executable = |path: &Path| {
        disk::write(path, peer).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    };
    let rec = registry::get(agent).unwrap();
    let op = uuid::Uuid::new_v4().to_string();
    let base = root.join("harnesses").join(agent);
    let dir = base.join("versions").join(&op);
    let (rel, field, integrity, tree) = match agent {
        "codex" => {
            let modules = dir.join("node_modules");
            let bridge = modules.join("@agentclientprotocol/codex-acp");
            executable(&bridge.join("dist/index.js"));
            disk::directory(&modules.join(".bin")).unwrap();
            symlink(
                "../@agentclientprotocol/codex-acp/dist/index.js",
                modules.join(".bin/codex-acp"),
            )
            .unwrap();
            let arch = if cfg!(target_arch = "aarch64") {
                "arm64"
            } else {
                "x64"
            };
            let native = modules.join(format!("@openai/codex-linux-{arch}"));
            executable(&native.join(format!(
                "vendor/{}-unknown-linux-musl/bin/codex",
                std::env::consts::ARCH
            )));
            disk::json(
                &bridge.join("package.json"),
                &json!({"name":"@agentclientprotocol/codex-acp","version":"2.14.0"}),
            )
            .unwrap();
            disk::json(
                &modules.join("@openai/codex/package.json"),
                &json!({"name":"@openai/codex","version":"0.176.0"}),
            )
            .unwrap();
            disk::json(
                &native.join("package.json"),
                &json!({"name":"@openai/codex","version":format!("0.176.0-linux-{arch}")}),
            )
            .unwrap();
            (
                "node_modules/.bin/codex-acp",
                "OPENAI_API_KEY",
                format!("sha512-{}", "a".repeat(88)),
                Some(archive::npm_tree_sha(&modules).unwrap()),
            )
        }
        "antigravity" => {
            let rel = "antigravity";
            executable(&dir.join(rel));
            (
                rel,
                "GEMINI_API_KEY",
                format!("sha256:{}", rec.binary().unwrap().sha256),
                None,
            )
        }
        "mistral-vibe" => {
            let rel = ".venv/bin/vibe-acp";
            executable(&dir.join(rel));
            let lock = b"mistral-vibe==3.2.1 --hash=sha256:fixture\n";
            disk::write(&dir.join("requirements.txt"), lock).unwrap();
            (
                rel,
                "MISTRAL_API_KEY",
                format!("requirements-sha256:{}", archive::sha(lock)),
                None,
            )
        }
        _ => unreachable!(),
    };
    let active = json!({"op":op,"relative":rel,"version":rec.version,
        "sha256":archive::file_sha(&dir.join(rel)).unwrap(),"npm_tree":tree,"integrity":integrity});
    disk::json(&dir.join("receipt.json"), &active).unwrap();
    disk::json(&base.join("active.json"), &active).unwrap();
    disk::json(
        &base.join("worker-auth.json"),
        &json!({(field):"DUMMY_ONLY"}),
    )
    .unwrap();
}

// Only the managed bridge is staged here. Unlike Worker fixtures there is
// no Worker credential, session, PATH fallback or alternate launch switch.
pub(crate) fn install_review_pi(root: &Path, peer: &[u8]) {
    let record = registry::get("pi").unwrap();
    let op = uuid::Uuid::new_v4().to_string();
    let base = root.join("harnesses/pi");
    let dir = base.join("versions").join(&op);
    let relative = "node_modules/.bin/pi-acp";
    let entry = dir.join(relative);
    disk::write(&entry, peer).unwrap();
    fs::set_permissions(&entry, fs::Permissions::from_mode(0o700)).unwrap();
    let active = json!({
        "op":op, "relative":relative, "version":record.version,
        "sha256":archive::file_sha(&entry).unwrap(),
        "npm_tree":archive::npm_tree_sha(&dir.join("node_modules")).unwrap(),
        "integrity":"offline-fixture"
    });
    disk::json(&dir.join("receipt.json"), &active).unwrap();
    disk::json(&base.join("active.json"), &active).unwrap();
}
