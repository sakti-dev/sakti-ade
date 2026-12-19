//! Mount as harnesses::worker_rpc so neither adapter needs public access to
//! private installation internals. Framing and lifecycle only; no shared policy.
use super::{
    Harnesses, disk,
    installation::Active,
    launch,
    process::Tree,
    providers::{codex::Login, vibe, vibe::plan as vibe_plan},
    registry, toolkits, vibe_codedb_command,
};
use crate::{
    builds::git,
    lifecycle_contract::PermissionMode,
    work_slices::{store::uuid, trees},
    worker_execution::{
        WorkerEvent, WorkerPort, WorkerRun,
        native_resume::{
            Negotiation, Request, Response, Verified,
            evidence::{self, Unique, require_scope},
            matches_store,
        },
    },
    worker_runtime_contract::{Enforcement, Mode, ModeCapability, ProviderCapability, Resume},
};
use sakti_runtime_contract::{DispatchState, RunErrorCode as E, RunFailure};
use serde_json::{Value, json};
use std::{
    fs,
    future::Future,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
    pin::Pin,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout, Command},
    sync::{mpsc, oneshot, watch},
    time::{Instant, timeout, timeout_at},
};

#[path = "acp/worker.rs"]
pub(crate) mod acp;
#[path = "providers/vibe/worker/codedb.rs"]
pub(crate) mod codedb_vibe;
#[path = "providers/codex/worker/driver.rs"]
mod codex_driver;

pub(crate) type Exchange<'a> = Pin<Box<dyn Future<Output = Result<(), E>> + Send + 'a>>;

pub(crate) struct Spec {
    pub id: &'static str,
    pub version: &'static str,
    pub option: &'static str,
    pub enforcement: Enforcement,
    pub locate: fn(&Path, &Path, &Value) -> Option<PathBuf>,
    pub credential: &'static str,
    pub configure: fn(&mut Command, &Path, &str) -> Result<(), E>,
    pub exchange: for<'a> fn(&'a mut Rpc<'_>, &'a WorkerRun, String) -> Exchange<'a>,
}

// Additional Worker-only wiring. The base installation, validation, lease,
// credential and shutdown fences are the same as for a legacy invocation.
#[allow(dead_code, reason = "Provider activation requires pinned conformance")]
pub(crate) struct NativeSpec {
    pub base: &'static Spec,
    pub configure: fn(&mut Command, &Path, &str, &Path) -> Result<(), E>,
    pub exchange: for<'a> fn(&'a mut Rpc<'_>, &'a WorkerRun, String, &'a Path) -> Exchange<'a>,
}

// Optional adapter-owned launch hook. The existing NativeSpec ABI (also
// constructed by standalone test crates) and all other providers stay intact.
type PrepareMcp = fn(&mut Command, &WorkerRun, &Path) -> Option<Value>;
#[derive(Clone, Copy, PartialEq, Eq)]
enum WorkerAuth {
    Slot,
    VibeKeyring,
    CodexLogin,
}
type Native = (&'static NativeSpec, PathBuf, PrepareMcp, WorkerAuth);

pub(crate) fn manifest(path: &Path) -> Option<Value> {
    disk::read(path, 256 * 1024).ok()
}

fn installed(h: &Harnesses, spec: &Spec) -> Option<PathBuf> {
    Some(checked_install(h, spec)?.0)
}

fn checked_install(h: &Harnesses, spec: &Spec) -> Option<(PathBuf, Value)> {
    if !cfg!(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )) {
        return None;
    }
    let record = registry::get(spec.id)?;
    let base = h.0.root.join("harnesses").join(spec.id);
    let path = base.join("active.json");
    if record.version != spec.version || git::exact(&base).is_err() {
        return None;
    }
    let active: Active = disk::read(&path, 16384).ok()?;
    let receipt = serde_json::to_value(&active).ok()?;
    if receipt["version"] != spec.version {
        return None;
    }
    let entry = active.checked(&base, record)?;
    let dir = base.join("versions").join(receipt["op"].as_str()?);
    if git::exact(&dir).is_err()
        || manifest(&dir.join("receipt.json"))? != receipt
        || manifest(&path)? != receipt
    {
        return None;
    }
    // installation.rs deliberately uses uv + requirements hashes for
    // managed Vibe, not the standalone registry tarball. Its locator checks
    // the exact lock digest; all binary installs keep the registry check.
    if spec.id != "mistral-vibe"
        && let Some(binary) = record.binary()
        && receipt["integrity"] != format!("sha256:{}", binary.sha256)
    {
        return None;
    }
    let exe = (spec.locate)(&dir, &entry, &receipt)?;
    let m = fs::symlink_metadata(&exe).ok()?;
    (exe.starts_with(&dir)
        && git::exact(&exe).is_ok()
        && launch::executable(&exe)
        && m.is_file()
        && m.mode() & 0o6022 == 0)
        .then_some((exe, receipt))
}

pub(crate) fn native_verified(h: &Harnesses, run: &WorkerRun, spec: &Spec) -> Option<Verified> {
    if spec.id == "codex" && !super::process::worker_scope_available(&run.data_root) {
        return None;
    }
    validate(h, run, spec).ok()?;
    let (exe, receipt) = checked_install(h, spec)?;
    let base = h.0.root.join("harnesses").join(spec.id);
    evidence::verified(run, json!([receipt, exe]), &base.join("worker-auth.json"))
}

pub(crate) fn codex_login_verified(
    h: &Harnesses,
    run: &WorkerRun,
    spec: &Spec,
) -> Option<Verified> {
    if !super::process::worker_scope_available(&run.data_root) {
        return None;
    }
    validate(h, run, spec).ok()?;
    let (exe, receipt) = codex_install(h, spec)?;
    let identity =
        serde_json::to_vec(&json!(["sakti.worker.codex.login.v1", receipt, exe])).ok()?;
    let mut verified = evidence::verified_identity(run, &identity)?;
    verified.policy = Login::configured().ok()?.bind(verified.policy);
    // A new app-server thread does not create its rollout until turn/start.
    // The Host still requires the persisted thread before marking it clean.
    verified.first_session_pending = true;
    verified.requires_principal = true;
    Some(verified)
}

fn local_codex(h: &Harnesses) -> Option<(PathBuf, Value)> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    for candidate in launch::trusted("codex") {
        let Ok(path) = candidate.canonicalize() else {
            continue;
        };
        if path.starts_with(&h.0.root) || !launch::executable(&path) {
            continue;
        }
        if let Some(stamp) = executable_stamp(&path) {
            return Some((path, stamp));
        }
    }
    None
}

fn executable_stamp(path: &Path) -> Option<Value> {
    let m = fs::metadata(path).ok()?;
    // SAFETY: geteuid reads the current process identity.
    (m.is_file()
        && m.mode() & 0o6022 == 0
        && (m.uid() == 0 || m.uid() == unsafe { libc::geteuid() }))
    .then(|| json!([path, m.dev(), m.ino(), m.len(), m.ctime(), m.ctime_nsec()]))
}

fn codex_install(h: &Harnesses, spec: &Spec) -> Option<(PathBuf, Value)> {
    local_codex(h).or_else(|| checked_install(h, spec))
}

pub(crate) use super::providers::codex::{
    Login as CodexLogin, client, locate_managed as locate_codex,
};

pub(crate) fn vibe_keyring_verified(
    h: &Harnesses,
    run: &WorkerRun,
    spec: &Spec,
) -> Option<Verified> {
    if !super::process::worker_scope_available(&run.data_root) {
        return None;
    }
    validate(h, run, spec).ok()?;
    let (exe, receipt) = checked_install(h, spec)?;
    let profile = vibe::keyring_config().ok()?;
    let identity = serde_json::to_vec(&json!([
        "sakti.worker.vibe.keyring.v1",
        receipt,
        exe,
        profile.to_string()
    ]))
    .ok()?;
    Some(Verified {
        requires_principal: true,
        first_session_pending: true,
        session: vibe_keyring_session,
        missing: vibe_keyring_pending,
        ..evidence::verified_identity(run, &identity)?
    })
}

pub(crate) fn vibe_keyring_session(run: &WorkerRun, store: &Path, id: &str) -> bool {
    matches_store(run, store) && vibe_plan::worker_session(store, &run.cwd, id)
}

fn vibe_keyring_pending(run: &WorkerRun, store: &Path, id: &str) -> bool {
    if !matches_store(run, store)
        || !uuid::Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id)
    {
        return false;
    }
    vibe_plan::worker_inventory(store, None)
}

pub(crate) use vibe::keyring_profile as vibe_keyring_profile;

pub(crate) fn vibe_principal(
    run: &WorkerRun,
    identity: &Value,
    domain: &Value,
) -> Result<[u8; 32], E> {
    use sha2::{Digest, Sha256};
    let account = vibe_plan::identity(identity, domain)?;
    let mut digest = Sha256::new();
    digest.update(b"sakti.worker.vibe.principal.v1");
    digest.update(run.attempt.attempt_id.as_bytes());
    digest.update(account.as_bytes());
    Ok(digest.finalize().into())
}

pub(crate) fn describe(h: &Harnesses, spec: &Spec) -> ProviderCapability {
    let supported = spec.id != "codex" || super::process::worker_scope_available(&h.0.root);
    let ready = supported
        && ((spec.id == "codex" && local_codex(h).is_some()) || installed(h, spec).is_some());
    ProviderCapability {
        agent_id: spec.id.into(),
        ready,
        modes: vec![ModeCapability {
            mode: Mode::FullAccess,
            enforcement: spec.enforcement,
            restart_on_change: true,
            pending_action_resume: Resume::NoPendingAction,
        }],
        blocker: (!ready).then(|| {
            (if supported {
                "runtime_unavailable"
            } else {
                "policy_unsupported"
            })
            .into()
        }),
    }
}

fn valid_id(id: &str) -> bool {
    uuid(id).as_deref() == Some(id)
}

pub(crate) fn token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

fn validate(h: &Harnesses, run: &WorkerRun, spec: &Spec) -> Result<String, E> {
    let c = &run.selection.configuration;
    if c.agent_id != spec.id
        || run.permission_mode != PermissionMode::FullAccess
        || run.checkpoint.is_some()
        || run.answer.is_some()
    {
        return Err(E::PolicyUnsupported);
    }
    let b = &run.build;
    let a = &run.attempt;
    if run.data_root != h.0.root
        || [
            &b.mission_id,
            &b.build_id,
            &a.attempt_id,
            &a.project_id,
            &run.operation_id,
        ]
        .iter()
        .any(|id| !valid_id(id))
        || run
            .selection
            .profile_id
            .as_deref()
            .is_some_and(|p| !valid_id(p))
        || b.build_id != a.build_id
        || b.mission_id != run.specification.mission_id
        || b.spec_revision == 0
        || b.spec_revision != run.specification.revision
        || a.slice_id != run.slice.id
        || !token(&a.slice_id)
        || a.project_id != run.slice.project_id
        || run.cwd != trees::path(&h.0.root, &b.mission_id, &a.attempt_id)
        || run.cwd.to_str().is_none()
        || git::exact(&run.cwd).is_err()
        || !run.cwd.is_dir()
        || c.model.as_deref().is_some_and(|m| !token(m))
        || c.options
            .iter()
            .any(|(key, value)| key != spec.option || !token(value))
    {
        return Err(E::UnsupportedConfiguration);
    }
    // Do not let a checkout supply agent config, MCP, plugins or login state.
    for dir in run.cwd.ancestors() {
        for item in [
            ".codex",
            ".agents",
            ".gemini",
            ".agent",
            ".antigravity",
            ".mcp.json",
        ] {
            if !matches!(dir.join(item).symlink_metadata(),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound)
            {
                return Err(E::PolicyUnsupported);
            }
        }
    }
    if spec.id == "mistral-vibe"
        && run.cwd.ancestors().any(|p| {
            [".vibe", ".env"].iter().any(|file| {
                !matches!(p.join(file).symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
            })
        })
    {
        return Err(E::PolicyUnsupported);
    }
    let input = json!({"operation":run.operation_id,"build":b,"attempt":a,
                       "slice":run.slice,"specification":run.specification});
    let prompt = sakti_runtime_contract::prompts::worker(&input);
    if prompt.len() > 256 * 1024 {
        return Err(E::UnsupportedConfiguration);
    }
    Ok(prompt)
}

struct Home(PathBuf, String, bool);
impl Drop for Home {
    fn drop(&mut self) {
        if self.2 {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

fn command(
    h: &Harnesses,
    spec: &Spec,
    run: &WorkerRun,
    native: Option<&Native>,
) -> Result<(Command, Home, String, Option<Value>), E> {
    if spec.id == "codex" && !super::process::worker_scope_available(&run.data_root) {
        return Err(E::PolicyUnsupported);
    }
    let base = validate(h, run, spec)?;
    if let Some((_, store, _, _)) = native
        && (!matches_store(run, store)
            || run
                .follow_up
                .as_ref()
                .is_some_and(|chat| !chat.prior.is_empty()))
    {
        return Err(E::PolicyUnsupported);
    }
    let prompt = run.task_prompt(base, native.is_some())?;
    let auth = native.map_or(WorkerAuth::Slot, |config| config.3);
    let exe = if auth == WorkerAuth::CodexLogin {
        codex_install(h, spec).map(|(path, _)| path)
    } else {
        installed(h, spec)
    }
    .ok_or(E::Unavailable)?;
    let keyring = auth == WorkerAuth::VibeKeyring;
    let harnesses = h.0.root.join("harnesses");
    let base = match auth {
        WorkerAuth::VibeKeyring => harnesses.join("worker-homes"),
        WorkerAuth::CodexLogin => harnesses.join("codex/scoped-homes"),
        WorkerAuth::Slot => harnesses.join(spec.id).join("worker-homes"),
    };
    disk::directory(&base).map_err(|_| E::Unavailable)?;
    git::exact(&base).map_err(|_| E::Unavailable)?;
    let path = if spec.id == "codex" {
        base.join(&run.operation_id)
    } else {
        base.join(uuid::Uuid::new_v4().to_string())
    };
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&path)
        .map_err(|_| E::Unavailable)?;
    let mut home = Home(path, String::new(), true);
    if auth == WorkerAuth::Slot {
        home.1 = worker_key(&home.0, spec.credential)?;
    }
    let mut c = Command::new(exe);
    let path = std::env::var_os("PATH").ok_or(E::Unavailable)?;
    let trusted = std::env::split_paths(&path).filter(|p| {
        p.is_absolute()
            && p.canonicalize().is_ok_and(|d| !d.starts_with(&h.0.root))
            && p.metadata()
                .is_ok_and(|m| m.is_dir() && m.mode() & 0o022 == 0)
    });
    c.env_clear()
        .current_dir(&run.cwd)
        .env(
            "PATH",
            std::env::join_paths(trusted).map_err(|_| E::Unavailable)?,
        )
        .env("HOME", &home.0)
        .env("XDG_CONFIG_HOME", home.0.join(".config"))
        .env("XDG_DATA_HOME", home.0.join(".local/share"))
        .env("TMPDIR", &home.0)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0");
    for k in ["LANG", "SSL_CERT_FILE", "SSL_CERT_DIR"] {
        if let Some(v) = std::env::var_os(k) {
            c.env(k, v);
        }
    }
    let mcp_server = if let Some((provider, store, prepare, _)) = native {
        (provider.configure)(&mut c, &home.0, &home.1, store)?;
        if keyring {
            for key in ["DBUS_SESSION_BUS_ADDRESS", "XDG_RUNTIME_DIR"] {
                if let Some(value) = std::env::var_os(key) {
                    c.env(key, value);
                }
            }
        }
        let server = prepare(&mut c, run, &home.0);
        require_scope(&mut c, run)?;
        server
    } else {
        (spec.configure)(&mut c, &home.0, &home.1)?;
        None
    };
    #[cfg(target_os = "linux")]
    {
        let host = std::process::id();
        // SAFETY: Linux syscalls only, before exec; close the parent-death race.
        unsafe {
            c.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0
                    || libc::getppid() as u32 != host
                {
                    return Err(std::io::Error::from_raw_os_error(libc::ECANCELED));
                }
                Ok(())
            });
        }
    }
    Ok((c, home, prompt, mcp_server))
}

fn failure(code: E, sent: bool) -> RunFailure {
    RunFailure {
        code,
        dispatch: if sent {
            DispatchState::Dispatched
        } else {
            DispatchState::NotDispatched
        },
    }
}

pub(crate) fn port(h: Harnesses, spec: &'static Spec) -> WorkerPort {
    launcher(h, spec, None)
}

#[allow(
    dead_code,
    reason = "Integration owner enables reviewed providers only"
)]
pub(crate) fn native_port(h: Harnesses, spec: &'static NativeSpec, store: PathBuf) -> WorkerPort {
    native_port_with_mcp(h, spec, store, |_, _, _| None)
}

pub(crate) fn native_port_with_mcp(
    h: Harnesses,
    spec: &'static NativeSpec,
    store: PathBuf,
    prepare: PrepareMcp,
) -> WorkerPort {
    launcher(h, spec.base, Some((spec, store, prepare, WorkerAuth::Slot)))
}

pub(crate) fn vibe_keyring_port(
    h: Harnesses,
    spec: &'static NativeSpec,
    store: PathBuf,
) -> WorkerPort {
    launcher(
        h,
        spec.base,
        Some((spec, store, |_, _, _| None, WorkerAuth::VibeKeyring)),
    )
}

pub(crate) fn codex_login_port(
    h: Harnesses,
    spec: &'static NativeSpec,
    store: PathBuf,
) -> WorkerPort {
    launcher(
        h,
        spec.base,
        Some((spec, store, |_, _, _| None, WorkerAuth::CodexLogin)),
    )
}

fn launcher(h: Harnesses, spec: &'static Spec, native: Option<Native>) -> WorkerPort {
    Arc::new(move |run, events, stop| {
        let harness = h.clone();
        let native = native.clone();
        Box::pin(async move {
            let pre = |e| failure(e, false);
            let _lease = harness.lease().map_err(pre)?;
            let mut shutdown = harness.0.stop.subscribe();
            let mut stop = stop;
            if *stop.borrow() || stop.has_changed().is_err() || *shutdown.borrow() {
                return Err(pre(E::Cancelled));
            }
            let h = harness.clone();
            let input = run.clone();
            let config = native.clone();
            let setup =
                tokio::task::spawn_blocking(move || command(&h, spec, &input, config.as_ref()));
            let (mut cmd, mut home, prompt, mcp_server) = tokio::select! {
                biased;
                _ = stop.wait_for(|v| *v) => return Err(pre(E::Cancelled)),
                _ = shutdown.wait_for(|v| *v) => return Err(pre(E::Cancelled)),
                result = timeout(Duration::from_secs(30), setup) => {
                    result.map_err(|_| pre(E::Timeout))?.map_err(|_| pre(E::Unavailable))?.map_err(pre)?
                }
            };
            let keyring = native
                .as_ref()
                .is_some_and(|config| config.3 == WorkerAuth::VibeKeyring);
            let mut command_grant = None;
            let mut lifecycle = None;
            let mut worker_hints = String::new();
            let codex = spec.id == "codex";
            let scoped = codex || keyring;
            if codex
                && let Some(grant) = toolkits::worker(&run.data_root, &run.cwd, &run.operation_id)
                    .await
                    .filter(|grant| grant.worker_matches(&run.selection.configuration))
            {
                lifecycle =
                    Some(toolkits::mcp::Bridge::stdio(&grant).map_err(|_| pre(E::Unavailable))?);
                worker_hints.push('\n');
                worker_hints.push_str(&grant.guidance());
            }
            if keyring {
                command_grant = vibe_codedb_command::prepare(
                    &mut cmd,
                    &home.0,
                    &run.data_root,
                    &run.cwd,
                    &run.operation_id,
                    true,
                )
                .await;
                if let Some(grant) = &command_grant {
                    vibe::codedb_launcher(&mut cmd, &home.0).map_err(pre)?;
                    worker_hints.push('\n');
                    worker_hints.push_str(grant.guidance());
                }
                if let Some(grant) = toolkits::worker(&run.data_root, &run.cwd, &run.operation_id)
                    .await
                    .filter(|grant| grant.worker_matches(&run.selection.configuration))
                {
                    lifecycle = Some(
                        toolkits::mcp::Bridge::prepare_command(&mut cmd, &grant, true)
                            .map_err(|_| pre(E::Unavailable))?,
                    );
                    if lifecycle.is_some() {
                        worker_hints.push_str("\nOptional Sakti tools: pipe one JSON object to \"$SAKTI_LIFECYCLE\". Send {} to list tools. Never print your environment.\n");
                        worker_hints.push_str(&grant.guidance());
                        if let Some(skills) = grant.command_skill_hint() {
                            worker_hints.push('\n');
                            worker_hints.push_str(&skills);
                        }
                    }
                }
            }
            if lifecycle.is_none() {
                worker_hints.push_str("\n\nCapabilities for this turn\nSakti tools: none.");
            }
            if events.is_closed()
                || *stop.borrow()
                || stop.has_changed().is_err()
                || *shutdown.borrow()
            {
                return Err(pre(E::Cancelled));
            }
            let mut tree = if scoped {
                // Disarm automatic removal before ownership leaves this task.
                // Recovery retains the operation home on uncertain launch.
                home.2 = false;
                let root = run.data_root.clone();
                let op = run.operation_id.clone();
                match tokio::task::spawn_blocking(move || {
                    Tree::required_worker_scope(cmd, &root, &op)
                })
                .await
                .unwrap_or(Err(E::Cancelled))
                {
                    Ok(tree) => tree,
                    Err(E::Cancelled) => {
                        let _ = events.send(WorkerEvent::ReapFailed).await;
                        return Err(pre(E::Cancelled));
                    }
                    Err(error) => {
                        home.2 = true;
                        return Err(pre(error));
                    }
                }
            } else {
                Tree::managed(cmd, &run.data_root, Some(&run.operation_id)).map_err(pre)?
            };
            let stderr = if scoped {
                tree.child.stderr.take().map(codex_driver::drain)
            } else {
                None
            };
            let group = tree.child.id().unwrap_or(0);
            if let Some(bridge) = &lifecycle {
                if scoped {
                    let bound = tree
                        .scope_cgroup()
                        .is_some_and(|scope| bridge.bind_scope(group, scope).is_ok());
                    if !bound {
                        home.2 = codex_driver::cleanup(tree, &run).await;
                        if !home.2 {
                            let _ = events.send(WorkerEvent::ReapFailed).await;
                        }
                        return Err(pre(E::PolicyUnsupported));
                    }
                } else {
                    bridge.bind(group);
                }
            }
            let input = tree.child.stdin.take().expect("Tree uses piped stdin");
            let output = BufReader::new(tree.child.stdout.take().expect("Tree uses piped stdout"));
            let tree = Arc::new(tree);
            let mut rpc = Rpc {
                input,
                output,
                tree: &tree,
                scoped_op: scoped.then_some(run.operation_id.as_str()),
                mcp_server,
                native: native.as_ref().map(|(_, store, _, _)| NativeState {
                    operation: &run.operation_id,
                    store,
                    phase: Phase::New,
                }),
                keyring,
                codex_login: native
                    .as_ref()
                    .is_some_and(|config| config.3 == WorkerAuth::CodexLogin),
                command_grant: command_grant.as_ref(),
                lifecycle: lifecycle.as_ref(),
                worker_hints,
                events: &events,
                stop: stop.clone(),
                shutdown: shutdown.clone(),
                home: &home.0,
                root: &harness.0.root,
                credential: &home.1,
                first: Instant::now() + Duration::from_secs(20),
                sent: false,
                frames: 0,
                bytes: 0,
                text: String::new(),
                cancel: None,
            };
            let exchange = async {
                // SAFETY: query only the just-spawned process owned by Tree.
                if group < 2 || unsafe { libc::getpgid(group as i32) } != group as i32 {
                    return Err(E::Protocol);
                }
                rpc.membership().await?;
                let (ack, accepted) = oneshot::channel();
                timeout_at(rpc.first, async {
                    events
                        .send(WorkerEvent::Launched(group, ack))
                        .await
                        .map_err(|_| E::Cancelled)?;
                    accepted.await.map_err(|_| E::Cancelled)
                })
                .await
                .map_err(|_| E::Timeout)??;
                rpc.membership().await?;
                if let Some((provider, store, _, _)) = &native {
                    (provider.exchange)(&mut rpc, &run, prompt, store).await?;
                    if !rpc.sent {
                        return Err(E::Protocol);
                    }
                    Ok(())
                } else {
                    let prompt = format!("{}\n\n{prompt}", rpc.worker_hints.trim_start());
                    if prompt.len() > 256 * 1024 {
                        return Err(E::UnsupportedConfiguration);
                    }
                    (spec.exchange)(&mut rpc, &run, prompt).await
                }
            };
            let mut result = tokio::select! {
                biased;
                _ = stop.wait_for(|v| *v) => Err(E::Cancelled),
                _ = shutdown.wait_for(|v| *v) => Err(E::Cancelled),
                _ = events.closed() => Err(E::Cancelled),
                value = timeout(Duration::from_secs(170), exchange) => value.unwrap_or(Err(E::Timeout)),
            };
            if result.is_err()
                && let Some(cancel) = rpc.cancel.take()
            {
                if codex {
                    let _ = timeout(Duration::from_millis(100), rpc.codex_io().send(&cancel)).await;
                } else {
                    let _ = timeout(Duration::from_millis(100), rpc.send(&cancel)).await;
                }
            }
            // A terminal frame by itself cannot prove that the runner stopped.
            // Close stdin; never serve a late request. The scoped route
            // requires an independent durable empty proof, not stdout EOF.
            if result.is_ok()
                && let Some(bridge) = &lifecycle
                && let Some(report) = bridge.finish().await
            {
                result = rpc.visible(&Value::String(report));
            }
            let Rpc {
                input,
                mut output,
                text,
                sent,
                ..
            } = rpc;
            if let Some(grant) = command_grant {
                grant.close().await;
            }
            drop(lifecycle);
            drop(input);
            // Cancellation can race an in-flight live membership check.
            let Some(mut tree) = codex_driver::reclaim(tree).await else {
                let _ = events.send(WorkerEvent::ReapFailed).await;
                return Err(failure(E::Cancelled, true));
            };
            if result.is_ok() {
                let exit = async {
                    let mut trailing = [0; 1];
                    if (!scoped && output.read(&mut trailing).await.map_err(|_| E::Protocol)? != 0)
                        || !tree.child.wait().await.map_err(|_| E::Protocol)?.success()
                    {
                        return Err(E::Protocol);
                    }
                    Ok(())
                };
                result = tokio::select! {
                    biased;
                    _ = stop.wait_for(|v| *v) => Err(E::Cancelled),
                    _ = shutdown.wait_for(|v| *v) => Err(E::Cancelled),
                    r = timeout(Duration::from_secs(2), exit) => r.unwrap_or(Err(E::Timeout)),
                };
                // Vibe can finish the turn and persist its checkpoint while
                // its background client keeps stdout open. Stop the owned
                // scope below and require the checkpoint at the Host fence.
                if (keyring || scoped) && result == Err(E::Timeout) {
                    result = Ok(());
                }
            }
            let reaped = if scoped {
                let empty = codex_driver::cleanup(tree, &run).await;
                home.2 = empty;
                if let Some(task) = stderr {
                    task.abort();
                }
                empty
            } else {
                matches!(timeout(Duration::from_secs(4), tree.reap()).await, Ok(Ok(())))
                    && group > 1
                    // SAFETY: legacy signal 0 verifies group absence, never sends a signal.
                    && unsafe { libc::kill(-(group as i32), 0) } == -1
                    && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
            };
            if !reaped {
                let _ = events.send(WorkerEvent::ReapFailed).await;
                return Err(failure(
                    if scoped { E::Cancelled } else { E::Protocol },
                    true,
                ));
            }
            if !text.is_empty() && events.send(WorkerEvent::Text(text)).await.is_err() {
                result = Err(E::Cancelled);
            }
            result.map_err(|e| failure(e, sent))
        })
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    New,
    Open,
    Replacing,
    Granted,
    Closed,
}

struct NativeState<'a> {
    operation: &'a str,
    store: &'a Path,
    phase: Phase,
}

const FRAME_LIMIT: usize = 1024 * 1024;

pub(crate) async fn send_frame(input: &mut ChildStdin, frame: &Value) -> Result<(), E> {
    let mut bytes = serde_json::to_vec(frame).map_err(|_| E::Protocol)?;
    if bytes.len() > FRAME_LIMIT {
        return Err(E::Protocol);
    }
    bytes.push(b'\n');
    timeout(Duration::from_secs(5), input.write_all(&bytes))
        .await
        .map_err(|_| E::Timeout)?
        .map_err(|_| E::Protocol)
}

pub(crate) async fn read_frame(
    output: &mut BufReader<ChildStdout>,
    remaining: usize,
    skip_blank_lines: bool,
) -> Result<(Value, usize), E> {
    let mut bytes = Vec::new();
    let mut used = 0;
    loop {
        let limit = FRAME_LIMIT.min(remaining - used);
        bytes.clear();
        output
            .take((limit + 2) as u64)
            .read_until(b'\n', &mut bytes)
            .await
            .map_err(|_| E::Protocol)?;
        if bytes.pop() != Some(b'\n') || bytes.len() > limit {
            return Err(E::Protocol);
        }
        used += bytes.len();
        if skip_blank_lines && bytes.iter().all(u8::is_ascii_whitespace) {
            // Charge the newline too, so blank frames consume the budget.
            if used == remaining {
                return Err(E::Protocol);
            }
            used += 1;
            continue;
        }
        let Unique(frame) = serde_json::from_slice(&bytes).map_err(|_| E::Protocol)?;
        return if frame.is_object() {
            Ok((frame, used))
        } else {
            Err(E::Protocol)
        };
    }
}

pub(crate) struct Rpc<'a> {
    tree: &'a Arc<Tree>,
    scoped_op: Option<&'a str>,
    keyring: bool,
    codex_login: bool,
    command_grant: Option<&'a vibe_codedb_command::CommandGrant>,
    lifecycle: Option<&'a toolkits::mcp::Bridge>,
    worker_hints: String,
    native: Option<NativeState<'a>>,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    events: &'a mpsc::Sender<WorkerEvent>,
    stop: watch::Receiver<bool>,
    shutdown: watch::Receiver<bool>,
    #[allow(
        dead_code,
        reason = "Only a joined ACP adapter consumes this descriptor"
    )]
    pub mcp_server: Option<Value>,
    pub home: &'a Path,
    root: &'a Path,
    credential: &'a str,
    first: Instant,
    sent: bool,
    frames: usize,
    bytes: usize,
    text: String,
    pub cancel: Option<Value>,
}

impl Rpc<'_> {
    async fn membership(&self) -> Result<(), E> {
        if let Some(op) = self.scoped_op {
            self.active()?;
            let tree = Arc::clone(self.tree);
            let root = self.root.to_owned();
            let operation = op.to_owned();
            return tokio::task::spawn_blocking(move || {
                tree.verify()?;
                match super::worker_scope_proven_empty(&root, &operation) {
                    Ok(Some(false)) => Ok(()),
                    _ => Err(E::Cancelled),
                }
            })
            .await
            .map_err(|_| E::Cancelled)?;
        }
        self.tree.verify()?;
        if let Some(native) = &self.native {
            self.active()?;
            if !matches!(
                super::worker_scope_proven_empty(self.root, native.operation),
                Ok(Some(false))
            ) {
                return Err(E::PolicyUnsupported);
            }
        }
        Ok(())
    }

    #[allow(dead_code, reason = "Native exchanges are activated separately")]
    pub(crate) async fn native_request(
        &mut self,
        run: &WorkerRun,
        request: Request,
    ) -> Result<Response, E> {
        self.membership().await?;
        let native = self.native.as_mut().ok_or(E::PolicyUnsupported)?;
        // A timeout, cancelled oneshot or malformed response closes this
        // handshake. The Host independently enforces the same ordering.
        let phase = std::mem::replace(&mut native.phase, Phase::Closed);
        if self.sent
            || native.operation != run.operation_id
            || self.root != run.data_root
            || !matches_store(run, native.store)
        {
            return Err(E::Protocol);
        }
        let expected = match (phase, &request) {
            (Phase::New, Request::Open) => Phase::Open,
            (Phase::Open, Request::Missing { .. }) => Phase::Replacing,
            (Phase::Open, Request::Principal(_)) if self.keyring || self.codex_login => Phase::Open,
            (Phase::Open | Phase::Replacing, Request::Ready { .. }) => Phase::Granted,
            _ => return Err(E::Protocol),
        };
        let (ack, response) = oneshot::channel();
        let event = Negotiation {
            operation: native.operation.to_owned(),
            request,
            ack,
        };
        let response = timeout_at(self.first, async {
            self.events
                .send(WorkerEvent::Native(event))
                .await
                .map_err(|_| E::Cancelled)?;
            response.await.map_err(|_| E::PolicyUnsupported)
        })
        .await
        .map_err(|_| E::Timeout)??;
        self.membership().await?;
        let native = self.native.as_mut().ok_or(E::PolicyUnsupported)?;
        if !matches_store(run, native.store) {
            return Err(E::PolicyUnsupported);
        }
        match (expected, &response) {
            (Phase::Open, Response::Open { store, restore })
                if store.as_os_str() == native.store.as_os_str()
                    && restore.is_some() == run.follow_up.is_some() => {}
            (Phase::Replacing, Response::Replacement) => {}
            (Phase::Open, Response::PrincipalAccepted) if self.keyring || self.codex_login => {}
            (Phase::Granted, Response::Prompt { history })
                if history.is_some() == (phase == Phase::Replacing) => {}
            _ => return Err(E::Protocol),
        }
        native.phase = expected;
        Ok(response)
    }

    pub(crate) async fn confirm_principal(
        &mut self,
        run: &WorkerRun,
        principal: [u8; 32],
    ) -> Result<(), E> {
        match self
            .native_request(run, Request::Principal(principal))
            .await?
        {
            Response::PrincipalAccepted => Ok(()),
            _ => Err(E::AuthRequired),
        }
    }

    pub(crate) async fn confirm_codex_runtime(
        &mut self,
        run: &WorkerRun,
        agent: &Value,
    ) -> Result<(), E> {
        use sha2::{Digest, Sha256};
        let version = agent
            .as_str()
            .and_then(|s| s.split_once(" ("))
            .map(|(prefix, _)| prefix)
            .filter(|s| token(s))
            .ok_or(E::Protocol)?;
        let pid = self.tree.child.id().ok_or(E::Protocol)?;
        let path = fs::read_link(format!("/proc/{pid}/exe")).map_err(|_| E::Unavailable)?;
        let stamp = executable_stamp(&path).ok_or(E::Unavailable)?;
        let bytes = serde_json::to_vec(&("sakti.worker.codex.process.v1", stamp, version))
            .map_err(|_| E::Protocol)?;
        self.confirm_principal(run, Sha256::digest(bytes).into())
            .await
    }

    // The factory path is launch configuration, not permission to open a
    // session. Even a prior binding is revealed only after Launched and Open.
    pub(crate) async fn native_open(
        &mut self,
        run: &WorkerRun,
        store: &Path,
    ) -> Result<Option<String>, E> {
        let Response::Open {
            store: actual,
            restore,
        } = self.native_request(run, Request::Open).await?
        else {
            return Err(E::Protocol);
        };
        if actual.as_os_str() != store.as_os_str() {
            return Err(E::PolicyUnsupported);
        }
        Ok(restore)
    }

    // No error from a provider is a Missing signal. A wholly empty, intact
    // one-session store is independently checked here and by the Host. Do
    // this only after verifying the provider can perform the requested RPC.
    pub(crate) async fn resolve(
        &mut self,
        run: &WorkerRun,
        store: &Path,
        restore: Option<String>,
    ) -> Result<Option<String>, E> {
        self.membership().await?;
        if let Some(id) = restore {
            if evidence::session(run, store, &id) {
                return Ok(Some(id));
            }
            if !evidence::missing(run, store, &id)
                || !matches!(
                    self.native_request(run, Request::Missing { id }).await?,
                    Response::Replacement
                )
            {
                return Err(E::PolicyUnsupported);
            }
        }
        evidence::empty(run, store)
            .then_some(None)
            .ok_or(E::PolicyUnsupported)
    }

    pub(crate) async fn prompt(
        &mut self,
        run: &WorkerRun,
        store: &Path,
        id: &str,
        policy: Option<[u8; 32]>,
        base: String,
    ) -> Result<String, E> {
        let session = if self.keyring {
            vibe_keyring_session
        } else {
            evidence::session
        };
        if !(session(run, store, id)
            || run.follow_up.is_none()
                && (self.keyring && vibe_keyring_pending(run, store, id)
                    || self.codex_login && evidence::missing(run, store, id)))
        {
            return Err(E::PolicyUnsupported);
        }
        let ready = Request::Ready {
            id: id.to_owned(),
            policy: policy.ok_or(E::PolicyUnsupported)?,
            bridge_context: None,
        };
        let Response::Prompt { history } = self.native_request(run, ready).await? else {
            return Err(E::Protocol);
        };
        let mut prompt = run.prompt_with_native(base, history)?;
        prompt.push_str(&self.worker_hints);
        if prompt.len() > 256 * 1024 {
            return Err(E::UnsupportedConfiguration);
        }
        Ok(prompt)
    }

    pub fn active(&self) -> Result<(), E> {
        if self.events.is_closed()
            || *self.stop.borrow()
            || self.stop.has_changed().is_err()
            || *self.shutdown.borrow()
            || self.shutdown.has_changed().is_err()
        {
            return Err(E::Cancelled);
        }
        Ok(())
    }

    pub async fn send(&mut self, frame: &Value) -> Result<(), E> {
        send_frame(&mut self.input, frame).await
    }

    pub async fn dispatch(
        &mut self,
        request: &Value,
        mut idle: impl FnMut(&Value) -> bool + Send,
    ) -> Result<(), E> {
        if self.sent {
            return Err(E::Protocol);
        }
        if let Some(native) = &mut self.native
            && std::mem::replace(&mut native.phase, Phase::Closed) != Phase::Granted
        {
            return Err(E::Protocol);
        }
        let (ack, accepted) = oneshot::channel();
        self.membership().await?;
        // Only setup metadata may race the durable ack. Never process a queued
        // action request as though it arrived after the prompt.
        let events = self.events;
        let wait = timeout_at(self.first, async move {
            events
                .send(WorkerEvent::Dispatch(ack))
                .await
                .map_err(|_| E::Cancelled)?;
            accepted.await.map_err(|_| E::Cancelled)
        });
        tokio::pin!(wait);
        loop {
            tokio::select! {
                biased;
                _ = self.output.fill_buf() => {
                    let frame = self.next().await?;
                    if frame.get("id").is_some() || !idle(&frame) {
                        #[cfg(test)]
                        if self.keyring {
                            tracing::info!(event = "conformance_provider_rpc", stage = "unexpected_pre_dispatch_frame",
                                method = frame["method"].as_str().unwrap_or("response"),
                                update = frame["params"]["update"]["sessionUpdate"].as_str().unwrap_or("unknown"));
                        }
                        return Err(E::Protocol);
                    }
                }
                result = &mut wait => {
                    result.map_err(|_| E::Timeout)??;
                    break;
                }
            }
        }
        self.membership().await?;
        // Even a partial write is an ambiguous dispatch. Never retry in this port.
        self.active()?;
        if let Some(grant) = self.command_grant {
            grant.arm();
        }
        if let Some(bridge) = self.lifecycle {
            bridge.arm();
        }
        self.sent = true;
        self.send(request).await
    }

    pub async fn next(&mut self) -> Result<Value, E> {
        self.active()?;
        self.frames += 1;
        if self.frames > 8192 {
            return Err(E::Protocol);
        }
        let deadline = if self.sent {
            Instant::now() + Duration::from_secs(55)
        } else {
            self.first
        };
        let (frame, bytes) = timeout_at(
            deadline,
            read_frame(&mut self.output, 8 * 1024 * 1024 - self.bytes, false),
        )
        .await
        .map_err(|_| E::Timeout)?
        .inspect_err(|_| {
            #[cfg(test)]
            if self.keyring {
                tracing::info!(
                    event = "conformance_provider_rpc",
                    stage = "provider_invalid_frame"
                );
            }
        })?;
        self.bytes += bytes;
        Ok(frame)
    }

    pub fn visible(&mut self, delta: &Value) -> Result<(), E> {
        if self.native.is_some() && !self.sent {
            return Err(E::Protocol);
        }
        let value = delta.as_str().ok_or(E::Protocol)?;
        if self.text.len() + value.len() > 32768 {
            return Err(E::ReplyTooLarge);
        }
        self.text.push_str(value);
        // Inspect accumulated text, including splits across frame boundaries.
        if self
            .root
            .to_str()
            .is_some_and(|root| self.text.contains(root))
            || (!self.credential.is_empty() && self.text.contains(self.credential))
            || self.text.contains("SAKTI_")
        {
            self.text.clear();
            return Err(E::Protocol);
        }
        Ok(())
    }
}

// Explicitly preprovisioned Worker-only API credential. Never inspect a user's
// profile, reuse a CLI session, use a keyring, or include it in a request/frame.
fn worker_key(home: &Path, field: &str) -> Result<String, E> {
    use std::{io::Read, os::unix::fs::OpenOptionsExt};
    let base = home
        .parent()
        .and_then(Path::parent)
        .ok_or(E::AuthRequired)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(base.join("worker-auth.json"))
        .map_err(|_| E::AuthRequired)?;
    let m = file.metadata().map_err(|_| E::AuthRequired)?;
    // SAFETY: read-only process identity query.
    if !m.is_file()
        || m.nlink() != 1
        || m.mode() & 0o077 != 0
        || m.uid() != unsafe { libc::geteuid() }
        || m.len() > 16384
    {
        return Err(E::AuthRequired);
    }
    let Unique(doc) = serde_json::from_reader(file.take(16384)).map_err(|_| E::AuthRequired)?;
    if !doc.as_object().is_some_and(|v| v.len() == 1) {
        return Err(E::AuthRequired);
    }
    let value = doc[field]
        .as_str()
        .filter(|key| {
            !key.is_empty() && key.len() <= 4096 && key.bytes().all(|b| b.is_ascii_graphic())
        })
        .ok_or(E::AuthRequired)?;
    Ok(value.into())
}

#[cfg(test)]
#[allow(
    dead_code,
    reason = "Only the joined Worker tests provision pinned peers"
)]
#[path = "../workers/execution/native_install_fixture.rs"]
pub(crate) mod fixture;
