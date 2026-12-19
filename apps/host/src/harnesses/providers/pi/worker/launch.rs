//! Native Pi Worker launch with Host-owned session and tool configuration.
use super::{codedb, configured};
use crate::{
    builds::git,
    harnesses::{Harnesses, WorkerRuntime, worker_pi_runtime},
    lifecycle_contract::PermissionMode,
    work_slices::{store::uuid, trees},
    worker_execution::{
        WorkerRun,
        native_resume::{Verified, evidence, matches_store},
    },
};
pub(super) use configured::model;
use sakti_runtime_contract::RunErrorCode as E;
use serde_json::json;
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use tokio::process::Command;

const POLICY: E = E::PolicyUnsupported;
const INVALID: E = E::UnsupportedConfiguration;

// Pi 0.99's built-in bash tool requests detached:true. Under the Host's
// no-setsid containment that would fail. Keep the shell in our supervised
// group, never forward authentication or policy environment to tool children.
// This fixed preload does not register tools or weaken the kernel guard.
const CHILD_ENV: &str = r#"import child from 'node:child_process';
import {syncBuiltinESMExports} from 'node:module';
const spawn = child.spawn;
child.spawn = function(file, argv, options) {
  if (!Array.isArray(argv)) { options = argv; argv = []; }
  const env = {...(options?.env ?? process.env)};
  for (const key of Object.keys(env)) {
    if (key.startsWith('SAKTI_') || key.endsWith('_API_KEY')) delete env[key];
  }
  return spawn(file, argv, {...options, env, detached: false});
};
syncBuiltinESMExports();
"#;

pub(super) fn read(path: &Path, max: u64) -> Option<Vec<u8>> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= max).then_some(bytes)
}

type Stamp = (u64, u64, i64, i64);

fn trusted(path: &Path) -> Option<Stamp> {
    let m = fs::metadata(path).ok()?;
    (m.is_file()
        && m.mode() & 0o111 != 0
        && m.mode() & 0o022 == 0
        && (m.uid() == 0 || m.uid() == unsafe { libc::geteuid() }))
    .then_some((m.dev(), m.ino(), m.ctime(), m.ctime_nsec()))
}

#[derive(PartialEq, Eq)]
pub(super) struct Runtime {
    root: PathBuf,
    program: PathBuf,
    node: Option<PathBuf>,
    legacy_entry: Option<PathBuf>,
    fingerprints: Vec<(PathBuf, Stamp)>,
}

pub(super) fn installed(h: &Harnesses) -> Option<Runtime> {
    let WorkerRuntime {
        root,
        executable: program,
        node,
        legacy_entry,
    } = worker_pi_runtime(h)?;
    git::exact(&root).ok()?;
    if !cfg!(target_os = "linux") {
        return None;
    }
    let fingerprints = std::iter::once(program.clone())
        .chain(node.clone())
        .chain(legacy_entry.clone().filter(|entry| entry != &program))
        .map(|path| {
            git::exact(&path).ok()?;
            if path.starts_with(root.join("missions")) {
                return None;
            }
            let stamp = trusted(&path)?;
            Some((path, stamp))
        })
        .collect::<Option<_>>()?;
    Some(Runtime {
        root,
        program,
        node,
        legacy_entry,
        fingerprints,
    })
}

fn profile_identity(run: &WorkerRun, profile: &configured::Model) -> Result<String, E> {
    profile.identity(&format!("worker:{}", run.attempt.attempt_id))
}

fn bind_profile(policy: [u8; 32], identity: &str) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(b"sakti.worker.pi.profile.v1");
    hash.update(policy);
    hash.update(identity.as_bytes());
    hash.finalize().into()
}

pub(super) fn verified(h: &Harnesses, run: &WorkerRun, configured_only: bool) -> Option<Verified> {
    if run.permission_mode != PermissionMode::FullAccess {
        return None;
    }
    let runtime = installed(h)?;
    let c = &run.selection.configuration;
    if run.data_root != runtime.root
        || c.agent_id != "pi"
        || run.checkpoint.is_some()
        || run.answer.is_some()
    {
        return None;
    }
    prompt(run).ok()?;
    let (provider, id) = model(c.model.as_deref()?)?;
    let package = json!(["pi-native-rpc", runtime.fingerprints]);
    let profile = configured::configured(provider, id).ok()?;
    if let Some(profile) = profile {
        if run.permission_mode != PermissionMode::FullAccess {
            return None;
        }
        let identity = profile_identity(run, &profile).ok()?;
        let install = serde_json::to_vec(&("sakti.worker.pi.configured.v1", package)).ok()?;
        let mut proof = evidence::verified_identity(run, &install)?;
        proof.policy = bind_profile(codedb::policy(run, proof.policy), &identity);
        return Some(proof);
    }
    if configured_only
        || !matches!(
            provider,
            "anthropic" | "google" | "mistral" | "openai" | "openrouter"
        )
    {
        return None;
    }
    let key = runtime
        .root
        .join("harnesses/pi/worker-auth")
        .join(format!("{provider}.json"));
    let mut proof = evidence::verified(run, package, &key)?;
    proof.policy = codedb::policy(run, proof.policy);
    Some(proof)
}

pub(super) fn protected(path: &Path, mode: u32) -> Result<fs::Metadata, E> {
    let m = fs::symlink_metadata(path).map_err(|_| POLICY)?;
    if m.uid() != unsafe { libc::geteuid() }
        || m.mode() & 0o7777 != mode
        || m.is_symlink()
        || (!m.is_dir() && m.nlink() != 1)
    {
        return Err(POLICY);
    }
    Ok(m)
}

pub(super) fn level(value: &str) -> bool {
    matches!(
        value,
        "off" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
    )
}

fn prompt(run: &WorkerRun) -> Result<String, E> {
    let valid = |s: &String| uuid(s).as_ref() == Some(s);
    let a = &run.attempt;
    let b = &run.build;
    let config = &run.selection.configuration;
    if ![
        &a.attempt_id,
        &a.project_id,
        &b.build_id,
        &b.mission_id,
        &run.operation_id,
    ]
    .into_iter()
    .all(valid)
        || run.selection.profile_id.as_ref().is_some_and(|s| !valid(s))
        || a.build_id != b.build_id
        || a.project_id != run.slice.project_id
        || a.slice_id != run.slice.id
        || a.slice_id.trim().is_empty()
        || b.mission_id != run.specification.mission_id
        || b.spec_revision == 0
        || b.spec_revision != run.specification.revision
        || config.model.as_deref().is_some_and(|s| model(s).is_none())
        || config
            .options
            .iter()
            .any(|(k, v)| k != "thought_level" || !level(v))
        || run.cwd.as_os_str()
            != trees::path(&run.data_root, &b.mission_id, &a.attempt_id).as_os_str()
        || git::exact(&run.cwd).is_err()
        || run.cwd.to_str().is_none()
    {
        return Err(INVALID);
    }
    let task = json!({"operation":run.operation_id,"build":b,"attempt":a,
                      "slice":run.slice,"specification":run.specification});
    let text = sakti_runtime_contract::prompts::worker(&task);
    (text.len() <= 256 * 1024).then_some(text).ok_or(INVALID)
}

struct Home(PathBuf, String);

impl Drop for Home {
    fn drop(&mut self) {
        if git::exact(&self.0).is_ok() && git::stamp(&self.0).ok().as_ref() == Some(&self.1) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

pub(super) struct Launch {
    runtime: Runtime,
    home: Home,
    cwd_stamp: String,
    codedb: Option<codedb::Profile>,
    profile_identity: Option<String>,
    pub prompt: String,
    sensitive: Vec<String>,
}

impl Launch {
    pub(super) fn prepare(
        h: &Harnesses,
        run: &WorkerRun,
        store: Option<&Path>,
    ) -> Result<(Self, Command), E> {
        let config = &run.selection.configuration;
        if config.agent_id != "pi"
            || run.checkpoint.is_some()
            || run.answer.is_some()
            || run.permission_mode != PermissionMode::FullAccess
        {
            return Err(POLICY);
        }
        if let Some(dir) = store
            && (!matches_store(run, dir)
                || run
                    .follow_up
                    .as_ref()
                    .is_some_and(|chat| !chat.prior.is_empty()))
        {
            return Err(POLICY);
        }
        let base = prompt(run)?;
        let runtime = installed(h).ok_or(E::Unavailable)?;
        if runtime.root.as_os_str() != run.data_root.as_os_str() {
            return Err(POLICY);
        }
        let prompt = run.task_prompt(base, store.is_some())?;
        let cwd_stamp = git::stamp(&run.cwd).map_err(|_| INVALID)?;
        let provider_home = run.data_root.join("harnesses/pi");
        match fs::DirBuilder::new().mode(0o700).create(&provider_home) {
            Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => return Err(POLICY),
            _ => {}
        }
        git::exact(&provider_home).map_err(|_| POLICY)?;
        let dir = provider_home.join(format!("worker-{}", run.operation_id));
        let mkdir = |p: &Path| {
            fs::DirBuilder::new()
                .mode(0o700)
                .create(p)
                .map_err(|_| POLICY)
        };
        mkdir(&dir)?;
        let home = Home(dir.clone(), git::stamp(&dir).map_err(|_| POLICY)?);
        let agent = dir.join("agent");
        mkdir(&agent)?;
        let preload = dir.join("owned-child.mjs");
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&preload)
            .and_then(|mut f| f.write_all(CHILD_ENV.as_bytes()))
            .map_err(|_| POLICY)?;
        let host_path = std::env::var_os("PATH").ok_or(E::Unavailable)?;
        let git_dir = std::env::split_paths(&host_path)
            .filter(|path| path.is_absolute())
            .filter_map(|path| path.canonicalize().ok())
            .find(|dir| {
                !dir.starts_with(&run.data_root)
                    && fs::metadata(dir).is_ok_and(|m| m.is_dir() && m.mode() & 0o022 == 0)
                    && trusted(&dir.join("git")).is_some()
            })
            .ok_or(E::Unavailable)?;
        let node_dir = runtime.node.as_deref().and_then(Path::parent);
        let path = std::env::join_paths(node_dir.into_iter().chain([
            git_dir.as_path(),
            Path::new("/usr/bin"),
            Path::new("/bin"),
        ]))
        .map_err(|_| POLICY)?;
        let mut cmd =
            if let Some((node, entry)) = runtime.node.as_ref().zip(runtime.legacy_entry.as_ref()) {
                let mut command = Command::new(node);
                command.arg("--import").arg(&preload).arg(entry);
                command
            } else {
                Command::new(&runtime.program)
            };
        cmd.current_dir(&run.cwd)
            .env_clear()
            .env("PATH", path)
            .env("HOME", &dir)
            .env("XDG_CONFIG_HOME", dir.join(".config"))
            .env("PI_CODING_AGENT_DIR", &agent)
            .env("PI_OFFLINE", "1")
            .env("PI_SKIP_VERSION_CHECK", "1")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args([
                "--mode",
                "rpc",
                "--no-session",
                "--no-extensions",
                "--no-skills",
                "--no-prompt-templates",
                "--no-themes",
                "--no-context-files",
                "--no-approve",
                "--offline",
            ]);
        // Optional, after the same model/worktree/mode validation on both routes.
        // Never start an MCP client on a restricted or read-only launch.
        let codedb = codedb::Profile::prepare(run, &dir, store);
        codedb::configure(&mut cmd, &dir, codedb.as_ref());
        let mut sensitive = vec!["SAKTI_".to_owned()];
        for path in
            std::iter::once(&run.data_root).chain(runtime.fingerprints.iter().map(|(path, _)| path))
        {
            sensitive.push(path.to_str().ok_or(POLICY)?.to_owned());
        }
        if let Some(profile) = &codedb {
            sensitive.push(profile.command.clone());
        }
        let selected = config.model.as_deref().and_then(model);
        let imported = match selected {
            Some((provider, id)) => configured::configured(provider, id)?,
            None => None,
        };
        let mut identity = None;
        if let (Some(profile), Some((provider, _))) = (imported, selected) {
            if store.is_some() {
                if run.permission_mode != PermissionMode::FullAccess {
                    return Err(POLICY);
                }
                identity = Some(profile_identity(run, &profile)?);
            }
            sensitive.push(profile.configure(&agent, &mut cmd)?);
            cmd.args(["--provider", provider]);
        } else {
            // Default and managed models retain their dedicated Worker credential.
            let (provider, field, value) =
                crate::worker_credentials::pi_launch_key(&run.data_root, selected.map(|(p, _)| p))?;
            cmd.env(field, &value);
            sensitive.push(value);
            cmd.args(["--provider", provider]);
        }
        if let Some((_, id)) = selected {
            cmd.args(["--model", id]);
        }
        if let Some(thinking) = config.options.get("thought_level") {
            cmd.arg("--thinking").arg(thinking);
        }
        // Never adopt an implicit last session, even for the native route.
        // Only switch_session, after Open, may select an owned file.
        if store.is_some() {
            evidence::require_scope(&mut cmd, run)?;
        }
        let launch = Self {
            runtime,
            home,
            cwd_stamp,
            codedb,
            profile_identity: identity,
            prompt,
            sensitive,
        };
        Ok((launch, cmd))
    }

    pub(super) fn bind_policy(&self, policy: [u8; 32]) -> [u8; 32] {
        self.profile_identity
            .as_deref()
            .map_or(policy, |identity| bind_profile(policy, identity))
    }

    pub(super) fn verify(&self, run: &WorkerRun, pid: u32) -> Result<(), E> {
        if self
            .runtime
            .fingerprints
            .iter()
            .any(|(path, stamp)| trusted(path) != Some(*stamp))
        {
            return Err(E::Unavailable);
        }
        if git::exact(&run.cwd).is_err()
            || git::stamp(&run.cwd).ok().as_ref() != Some(&self.cwd_stamp)
            || git::stamp(&self.home.0).ok().as_ref() != Some(&self.home.1)
            || fs::read_link(format!("/proc/{pid}/cwd")).ok().as_ref() != Some(&run.cwd)
            || unsafe { libc::getpgid(pid as i32) } != pid as i32
        {
            return Err(POLICY);
        }
        if let Some(profile) = &self.codedb {
            profile.verify(&self.home.0)?;
        }
        Ok(())
    }

    pub(super) fn has_codedb(&self) -> bool {
        self.codedb.is_some()
    }

    pub(super) fn check_tools(&self, session: &str, tools: &codedb::Tools) -> Result<(), E> {
        tools.check(&self.home.0, session, self.has_codedb())
    }

    pub(super) fn still_installed(&self, h: &Harnesses) -> bool {
        installed(h).as_ref() == Some(&self.runtime)
    }

    pub(super) fn public(&self, text: &str) -> bool {
        !self
            .sensitive
            .iter()
            .any(|value| text.contains(value.as_str()))
            && !text
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    }
}
