//! The managed ACP bridge invokes the Host's wrapper around the selected Pi RPC executable.
use super::super::{disk, installation::Active, launch, registry::Record};
pub(crate) mod config;
pub(in super::super) mod session;
pub(crate) mod wire;

use crate::plan::native::{Checkpoint, NativePlan};
use sakti_protocol::AgentSelection;
use sakti_runtime_contract::RunErrorCode as E;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use tokio::process::Command;
use uuid::Uuid;

pub(super) fn prepare(c: &mut Command) {
    c.env("PI_SKIP_VERSION_CHECK", "1");
}
const WRAPPER: &[u8] = include_bytes!("legacy-acp-rpc.sh");
const PROVIDER_KEYS: &[&str] = &[
    "OPENAI_API_KEY",
    "ANTHROPIC_API_KEY",
    "MISTRAL_API_KEY",
    "GEMINI_API_KEY",
    "OPENROUTER_API_KEY",
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LaunchMode {
    LegacyAcp,
    NativeRpc,
    OnboardingRpc,
    WorkerRpc,
}
pub(in super::super) struct Guard {
    dir: PathBuf,
    pub(in super::super) runtime: String,
    profile: Option<(String, String)>,
}
impl Drop for Guard {
    fn drop(&mut self) {
        // The private launch directory includes the disposable session copy.
        let _ = fs::remove_dir_all(&self.dir);
    }
}
impl Guard {
    pub(in super::super) fn matches_legacy_runtime(
        &self,
        root: &Path,
        record: &Record,
        prior: &Checkpoint,
    ) -> bool {
        let legacy = || {
            let base = root.join("harnesses/pi");
            let bridge = disk::read::<Active>(&base.join("active.json"), 16384)
                .ok()?
                .checked(&base, record)?;
            let program = rpc_program().ok()?;
            let entry = legacy_entry(&program);
            let node = launch::trusted("node").first()?.canonicalize().ok()?;
            super::super::roles::runtime(
                record,
                &[&bridge, &node, entry.as_ref().unwrap_or(&program)],
            )
            .ok()
        };
        legacy().is_some_and(|runtime| prior.runtime.as_ref() == Some(&runtime))
    }

    pub(in super::super) fn checkpoint(
        &self,
        cwd: &Path,
        session_id: &str,
        selection: &AgentSelection,
    ) -> Result<Option<Checkpoint>, E> {
        let Some((profile, salt)) = &self.profile else {
            return Ok(None);
        };
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.session())
            .map_err(|_| E::Protocol)?;
        if !file.metadata().is_ok_and(|metadata| metadata.is_file()) {
            return Err(E::Protocol);
        }
        const LIMIT: u64 = 8 * 1024 * 1024;
        let mut history = String::new();
        file.take(LIMIT + 1)
            .read_to_string(&mut history)
            .map_err(|_| E::Protocol)?;
        if history.len() as u64 > LIMIT || !history.ends_with('\n') {
            return Err(E::ReplyTooLarge);
        }
        let header: Value = serde_json::from_str(history.lines().next().ok_or(E::Protocol)?)
            .map_err(|_| E::Protocol)?;
        if header["type"] != "session"
            || header["id"] != session_id
            || header["cwd"].as_str() != cwd.to_str()
        {
            return Err(E::Protocol);
        }
        Ok(Some(Checkpoint {
            selection: selection.clone(),
            session_id: session_id.to_owned(),
            profile: profile.clone(),
            binding_salt: salt.clone(),
            runtime: Some(self.runtime.clone()),
            effective_model: None,
            history,
            vibe_session: None,
        }))
    }

    fn session(&self) -> PathBuf {
        self.dir.join("agent/sessions/plan.jsonl")
    }

    pub(super) fn system_prompt(&self, command: &mut Command, instructions: &str) -> Result<(), E> {
        let path = self.dir.join("system-prompt.md");
        disk::write(&path, instructions.as_bytes()).map_err(|_| E::Unavailable)?;
        command.arg("--system-prompt").arg(path);
        Ok(())
    }
    pub(in super::super) fn used(&self, scoped: bool) -> bool {
        let expected: &[u8] = if scoped {
            b"pi-0.99.0:scoped-lifecycle"
        } else {
            b"pi-0.99.0:no-tools:no-extensions"
        };
        let p = self.dir.join("invoked");
        fs::symlink_metadata(&p).is_ok_and(|m| m.is_file() && m.len() == expected.len() as u64)
            && fs::read(p).is_ok_and(|s| s == expected)
    }
}
fn legacy_entry(program: &Path) -> Option<PathBuf> {
    let entry = program.canonicalize().ok()?;
    let pkg = entry.parent()?.parent()?.parent()?;
    if entry != pkg.join("dist/bundle/cli.js") {
        return None;
    }
    let manifest = disk::read::<Value>(&pkg.join("package.json"), 262144).ok()?;
    (manifest["name"] == "@earendil-works/pi-coding-agent"
        && manifest["version"] == "0.99.0"
        && manifest["bin"]["pi"] == "dist/bundle/cli.js")
        .then_some(entry)
}

pub(in super::super) fn rpc_program() -> Result<PathBuf, E> {
    if let Some(configured) = std::env::var_os("SAKTI_PI_BIN") {
        let program = PathBuf::from(configured);
        return launch::executable(&program)
            .then_some(program)
            .ok_or(E::Unavailable);
    }
    launch::trusted("pi")
        .into_iter()
        .next()
        .ok_or(E::Unavailable)
}

pub(in super::super) fn guard(
    cmd: &mut Command,
    root: &Path,
    cwd: &Path,
    rec: &Record,
    exe: &Path,
    staged: Option<&Active>,
    settings: (Option<&str>, Option<&NativePlan>),
) -> Result<Option<Guard>, E> {
    if rec.key() != "pi" || rec.version != "0.0.36" {
        return Ok(None);
    }
    let base = root.join("harnesses/pi");
    let installed = staged
        .is_none()
        .then(|| disk::read::<Active>(&base.join("active.json"), 16384).ok())
        .flatten();
    let Some(a) = staged.or(installed.as_ref()) else {
        return Ok(None);
    };
    let Some(active) = a.checked(&base, rec) else {
        return Ok(None);
    };
    if active.canonicalize().ok() != exe.canonicalize().ok() {
        return Ok(None);
    }
    prepare_role(cmd, root, cwd, rec, exe, settings, LaunchMode::LegacyAcp)
}

fn prepare_role(
    cmd: &mut Command,
    root: &Path,
    cwd: &Path,
    rec: &Record,
    exe: &Path,
    settings: (Option<&str>, Option<&NativePlan>),
    mode: LaunchMode,
) -> Result<Option<Guard>, E> {
    let direct = mode != LaunchMode::LegacyAcp;
    let base = root.join("harnesses/pi");
    let program = rpc_program()?;
    let entry = legacy_entry(&program);
    let node = launch::trusted("node")
        .into_iter()
        .next()
        .and_then(|path| path.canonicalize().ok());
    if entry.is_some() && node.is_none() {
        return Err(E::Unavailable);
    }
    // The wrapper disables project trust and discovery, and both processes get
    // a private HOME. Allow the user's normal Pi and agent directories at the
    // original home, while still rejecting project markers near the role cwd.
    let user_home =
        std::env::var_os("HOME").and_then(|path| PathBuf::from(path).canonicalize().ok());
    if cwd.ancestors().any(|a| {
        user_home.as_deref() != Some(a)
            && [".pi", ".agents"]
                .iter()
                .any(|m| fs::symlink_metadata(a.join(m)).is_ok())
    }) {
        return Ok(None);
    }
    let runtime = if direct {
        // Native checkpoint compatibility is checked by loading the saved
        // session and verifying its ID, cwd and profile on every launch.
        "pi-native-rpc-v1".into()
    } else {
        let mut runtime_paths = vec![exe];
        runtime_paths.extend(node.as_deref());
        runtime_paths.push(entry.as_deref().unwrap_or(&program));
        super::super::roles::runtime(rec, &runtime_paths)?
    };
    let parent = base.join("private-sessions");
    disk::directory(&parent).map_err(|_| E::PolicyUnsupported)?;
    let dir = parent.join(Uuid::new_v4().to_string());
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .map_err(|_| E::PolicyUnsupported)?;
    let mut g = Guard {
        dir,
        profile: None,
        runtime,
    };
    let home = g.dir.join("home");
    disk::directory(&home).map_err(|_| E::PolicyUnsupported)?;
    let agent = g.dir.join("agent");
    disk::directory(&agent).map_err(|_| E::PolicyUnsupported)?;
    let wrapper = g.dir.join("pi-rpc");
    if !direct {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o700)
            .open(&wrapper)
            .map_err(|_| E::PolicyUnsupported)?;
        file.write_all(WRAPPER)
            .and_then(|_| file.sync_all())
            .map_err(|_| E::PolicyUnsupported)?;
        drop(file);
    }
    let path = std::env::join_paths(
        node.as_deref()
            .and_then(Path::parent)
            .into_iter()
            .chain([Path::new("/usr/bin"), Path::new("/bin")]),
    )
    .map_err(|_| E::PolicyUnsupported)?;
    cmd.env_clear()
        .env("PATH", path)
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("PI_CODING_AGENT_DIR", &agent)
        .env("PI_OFFLINE", "1")
        .env("PI_SKIP_VERSION_CHECK", "1");
    if direct {
        cmd.args(["--mode", "rpc"]);
    } else {
        cmd.env("PI_ACP_PI_COMMAND", &wrapper)
            .env("SAKTI_PI_RECEIPT", g.dir.join("invoked"));
        if let Some((entry, node)) = entry.zip(node) {
            cmd.env("SAKTI_PI_NODE", node).env("SAKTI_PI_ENTRY", entry);
        } else {
            cmd.env("SAKTI_PI_RPC_BIN", program);
        }
    }
    // Forward known provider keys and TLS settings. An explicitly selected
    // declarative model can supply its own key through the shared Pi importer.
    for &k in PROVIDER_KEYS
        .iter()
        .chain(&["SSL_CERT_FILE", "SSL_CERT_DIR", "LANG"])
    {
        if let Some(v) = std::env::var_os(k) {
            cmd.env(k, v);
        }
    }
    let (model, native) = settings;
    let previous = native.and_then(|plan| plan.previous.as_deref());
    let configured = model
        .and_then(config::model)
        .map(|(provider, model)| config::configured(provider, model))
        .transpose()
        .map_err(|error| {
            if previous.is_some() {
                E::AuthRequired
            } else {
                error
            }
        })?
        .flatten();
    if native.is_some() {
        if configured.is_some() || mode == LaunchMode::OnboardingRpc {
            let salt = previous.map_or_else(
                || Uuid::new_v4().to_string(),
                |prior| prior.binding_salt.clone(),
            );
            let profile = match configured.as_ref() {
                Some(model) => model.identity(&salt)?,
                None => {
                    // The private agent directory has no user auth files. The
                    // forwarded keys are the only ambient provider credentials.
                    let mut hash = Sha256::new();
                    hash.update(b"sakti.pi.onboarding.ambient.v1");
                    hash.update(salt.as_bytes());
                    for (key, value) in cmd.as_std().get_envs() {
                        if PROVIDER_KEYS.iter().any(|name| key == *name)
                            && let Some(value) = value
                        {
                            let bytes = value.as_encoded_bytes();
                            hash.update(key.as_encoded_bytes());
                            hash.update((bytes.len() as u64).to_be_bytes());
                            hash.update(bytes);
                        }
                    }
                    format!("{:x}", hash.finalize())
                }
            };
            let session = g.session();
            disk::directory(session.parent().ok_or(E::Unavailable)?).map_err(|_| E::Unavailable)?;
            if let Some(prior) = previous {
                if prior.profile != profile {
                    return Err(E::AuthRequired);
                }
                let header: Value =
                    serde_json::from_str(prior.history.lines().next().ok_or(E::Protocol)?)
                        .map_err(|_| E::Protocol)?;
                if prior.history.len() > 8 * 1024 * 1024
                    || !prior.history.ends_with('\n')
                    || header["type"] != "session"
                    || header["id"] != prior.session_id
                    || header["cwd"].as_str() != cwd.to_str()
                {
                    return Err(E::PolicyUnsupported);
                }
                disk::write(&session, prior.history.as_bytes()).map_err(|_| E::Unavailable)?;
            }
            if direct {
                cmd.arg("--session").arg(session);
            } else {
                cmd.env("SAKTI_PI_PLAN_SESSION", session);
            }
            g.profile = Some((profile, salt));
        } else if previous.is_some() {
            return Err(E::AuthRequired);
        }
    }
    if let Some(configured) = configured {
        configured.configure(&agent, cmd)?;
    }
    if direct && g.profile.is_none() && mode != LaunchMode::WorkerRpc {
        cmd.arg("--no-session");
    }
    Ok(Some(g))
}
