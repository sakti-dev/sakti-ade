//! Audited native Pi v0.99.0 + managed pi-acp v0.0.36 only. The bridge
//! explicitly passes PI_ACP_PI_COMMAND when spawning the native RPC process.
//! Do not authorize unverified global bridges or bare native launchers.
use super::super::{disk, installation::Active, launch, pi_configured, registry::Record};
use crate::plan::native::{Checkpoint, NativePlan};
use sakti_protocol::AgentSelection;
use sakti_runtime_contract::RunErrorCode as E;
use serde_json::Value;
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
const WRAPPER: &[u8] = include_bytes!("pi-rpc.sh");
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
            history,
            vibe_session: None,
        }))
    }

    fn session(&self) -> PathBuf {
        self.dir.join("agent/sessions/plan.jsonl")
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
fn native() -> Option<PathBuf> {
    launch::trusted("pi").into_iter().find_map(|p| {
        let entry = p.canonicalize().ok()?;
        let pkg = entry.parent()?.parent()?.parent()?;
        if entry != pkg.join("dist/bundle/cli.js") {
            return None;
        }
        let m = disk::read::<Value>(&pkg.join("package.json"), 262144).ok()?;
        (m["name"] == "@earendil-works/pi-coding-agent"
            && m["version"] == "0.99.0"
            && m["bin"]["pi"] == "dist/bundle/cli.js")
            .then_some(entry)
    })
}

pub(crate) fn worker_pi_runtime(
    h: &super::super::Harnesses,
) -> Option<(PathBuf, PathBuf, PathBuf, PathBuf)> {
    let root = &h.0.root;
    let base = root.join("harnesses/pi");
    let record = super::super::registry::get("pi")?;
    if *h.0.stop.borrow() || record.version != "0.0.36" {
        return None;
    }
    let active = disk::read::<Active>(&base.join("active.json"), 16384).ok()?;
    let executable = active.checked(&base, record)?;
    let node = launch::trusted("node").first()?.canonicalize().ok()?;
    Some((root.clone(), executable, node, native()?))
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
    let Some(entry) = native() else {
        return Ok(None);
    };
    let Some(node) = launch::trusted("node")
        .into_iter()
        .next()
        .and_then(|n| n.canonicalize().ok())
    else {
        return Ok(None);
    };
    // Neither native nor ACP should see custom project settings, pre-trust extensions,
    // or automatic package configuration, including from ancestors of the requested cwd.
    if cwd.ancestors().any(|a| {
        [".pi", ".agents"]
            .iter()
            .any(|m| fs::symlink_metadata(a.join(m)).is_ok())
    }) {
        return Ok(None);
    }
    let runtime = super::super::roles::runtime(rec, &[exe, &node, &entry])?;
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
    let Some(node_dir) = node.parent() else {
        return Ok(None);
    };
    let path = std::env::join_paths([node_dir, Path::new("/usr/bin"), Path::new("/bin")])
        .map_err(|_| E::PolicyUnsupported)?;
    cmd.env_clear()
        .env("PATH", path)
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("PI_CODING_AGENT_DIR", &agent)
        .env("PI_ACP_PI_COMMAND", &wrapper)
        .env("PI_OFFLINE", "1")
        .env("PI_SKIP_VERSION_CHECK", "1")
        .env("SAKTI_PI_NODE", node)
        .env("SAKTI_PI_ENTRY", entry)
        .env("SAKTI_PI_RECEIPT", g.dir.join("invoked"));
    // Forward known provider keys and TLS settings. An explicitly selected
    // declarative model can supply its own key through the shared Pi importer.
    for k in [
        "OPENAI_API_KEY",
        "ANTHROPIC_API_KEY",
        "MISTRAL_API_KEY",
        "GEMINI_API_KEY",
        "OPENROUTER_API_KEY",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "LANG",
    ] {
        if let Some(v) = std::env::var_os(k) {
            cmd.env(k, v);
        }
    }
    let (model, native) = settings;
    let previous = native.and_then(|plan| plan.previous.as_deref());
    let configured = model
        .and_then(pi_configured::model)
        .map(|(provider, model)| pi_configured::configured(provider, model))
        .transpose()
        .map_err(|error| {
            if previous.is_some() {
                E::AuthRequired
            } else {
                error
            }
        })?
        .flatten();
    if let Some(configured) = configured {
        if native.is_some() {
            let salt = previous.map_or_else(
                || Uuid::new_v4().to_string(),
                |prior| prior.binding_salt.clone(),
            );
            let profile = configured.identity(&salt)?;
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
            cmd.env("SAKTI_PI_PLAN_SESSION", session);
            g.profile = Some((profile, salt));
        }
        configured.configure(&agent, cmd)?;
    } else if previous.is_some() {
        return Err(E::AuthRequired);
    }
    Ok(Some(g))
}
