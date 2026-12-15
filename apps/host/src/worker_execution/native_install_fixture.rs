//! Synthetic distributions for offline tests; no network, credentials,
//! real package or change to the production launch resolver.
use super::super::{archive, disk, registry};
use serde_json::json;
use std::{fs, os::unix::fs::PermissionsExt, path::Path};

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
            let rel = "runtime/bin/codex";
            executable(&dir.join(rel));
            let pin = super::super::installation::codex_release::fixture(&dir);
            (rel, "OPENAI_API_KEY", pin, None::<String>)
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
    let sha = if agent == "codex" {
        archive::npm_tree_sha(&dir.join("runtime")).unwrap()
    } else {
        archive::file_sha(&dir.join(rel)).unwrap()
    };
    let active = json!({"op":op,"relative":rel,"version":rec.version,
        "sha256":sha,"npm_tree":tree,"integrity":integrity});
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
