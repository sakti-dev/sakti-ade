//! Managed Pi's blocking tool_call hook. The launch owner must first exclude
//! all other action sources, verify the installed hook and its ready receipt,
//! and use exactly the owned process as the peer. This is not an OS sandbox.
use super::{Builtin, RestrictedPiPort, context, unsupported};
use crate::{
    builds::git,
    lifecycle_contract::PermissionMode,
    work_slices::{store::uuid, trees},
    worker_execution::{WorkerEvent, WorkerRun},
    worker_runtime_contract::{PermissionProof, PiRestriction},
};
use sakti_runtime_contract::{DispatchState, RunErrorCode, RunFailure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
    sync::{mpsc, oneshot, watch},
    time::timeout,
};
use uuid::Uuid;

const MAX_LINE: usize = 65536;

pub(crate) fn extension_source() -> &'static str {
    include_str!("pi-extension.mjs")
}

struct Session {
    dir: PathBuf,
    stamp: String,
}

impl Drop for Session {
    fn drop(&mut self) {
        if git::exact(&self.dir).is_ok() && git::stamp(&self.dir).ok().as_ref() == Some(&self.stamp)
        {
            for name in ["s", "hook.mjs", "context", "ready", "switched"] {
                let _ = fs::remove_file(self.dir.join(name));
            }
            let _ = fs::remove_dir(&self.dir);
        }
    }
}

fn private(path: &Path) -> bool {
    git::exact(path).is_ok()
        && fs::symlink_metadata(path).is_ok_and(|m| {
            // SAFETY: geteuid has no arguments or memory preconditions.
            m.is_dir() && m.uid() == unsafe { libc::geteuid() } && m.mode() & 0o777 == 0o700
        })
}

fn file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut f = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

impl Session {
    fn prepare(run: &WorkerRun) -> Option<(Self, UnixListener, PiRestriction)> {
        let root = &run.data_root;
        if git::exact(root).is_err()
            || git::exact(&run.cwd).is_err()
            || run.cwd != trees::path(root, &run.build.mission_id, &run.attempt.attempt_id)
            || run.build.build_id != run.attempt.build_id
            || [
                &run.operation_id,
                &run.attempt.attempt_id,
                &run.build.mission_id,
            ]
            .into_iter()
            .any(|id| uuid(id).as_ref() != Some(id))
        {
            return None;
        }
        let target = context(run, &git::stamp(&run.cwd).ok()?)?;
        let parent = root.join("rp");
        let dir = parent.join(&run.operation_id);
        let socket_path = dir.join("s");
        if socket_path.as_os_str().len() > 107 {
            return None;
        }
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700);
        if let Err(e) = builder.create(&parent)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return None;
        }
        if !private(&parent) {
            return None;
        }
        builder.create(&dir).ok()?;
        let guard = Session {
            stamp: git::stamp(&dir).ok()?,
            dir: dir.clone(),
        };
        if !private(&dir) {
            return None;
        }
        let extension_path = dir.join("hook.mjs");
        file(&extension_path, extension_source().as_bytes()).ok()?;
        file(&dir.join("context"), target.as_bytes()).ok()?;
        let listener = UnixListener::bind(&socket_path).ok()?;
        fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o600)).ok()?;
        let secret = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        Some((
            guard,
            listener,
            PiRestriction {
                extension_path,
                socket_path,
                secret,
            },
        ))
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    version: u8,
    secret: String,
    permission_id: String,
    tool: String,
    args: Value,
    action_sha256: String,
    context_sha256: String,
}

#[derive(Serialize)]
struct Reply<'a> {
    version: u8,
    permission_id: &'a str,
    decision: &'a str,
}

// Compare normalized JSON to the actual line so duplicate fields, lossy
// numbers and nested ambiguous representations cannot be signed.
async fn request(stream: &mut UnixStream) -> Option<Frame> {
    let mut line = Vec::new();
    let mut input = BufReader::new(stream.take((MAX_LINE + 1) as u64));
    let n = input.read_until(b'\n', &mut line).await.ok()?;
    if n > MAX_LINE || line.pop() != Some(b'\n') || !input.buffer().is_empty() {
        return None;
    }
    let frame: Frame = serde_json::from_slice(&line).ok()?;
    let mut canonical = serde_json::to_value(&frame).ok()?;
    canonical.sort_all_objects();
    if serde_json::to_vec(&canonical).ok()? != line
        || frame.version != 1
        || !frame.args.is_object()
        || uuid(&frame.permission_id).as_ref() != Some(&frame.permission_id)
        || frame.tool.is_empty()
        || frame.tool.len() > 128
        || !frame
            .tool
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b":_-.".contains(&b))
    {
        return None;
    }
    Some(frame)
}

fn proof(run: &WorkerRun, frame: &Frame) -> Option<PermissionProof> {
    let directory = git::stamp(&run.cwd).ok()?;
    let context_sha256 = context(run, &directory)?;
    let mut action = serde_json::to_value((&frame.tool, &frame.args)).ok()?;
    action.sort_all_objects();
    let bytes = serde_json::to_vec(&action).ok()?;
    let action_sha256 = format!("{:x}", Sha256::digest(bytes));
    if frame.context_sha256 != context_sha256 || frame.action_sha256 != action_sha256 {
        return None;
    }
    Some(PermissionProof {
        permission_id: frame.permission_id.clone(),
        attempt_id: run.attempt.attempt_id.clone(),
        action_sha256,
        context_sha256,
    })
}

#[derive(PartialEq, Eq)]
struct Target {
    path: PathBuf,
    identity: Option<(u64, u64, i64, i64)>,
    edit: bool,
}

// Restrict automatic decisions to an unambiguous subset of Pi's path syntax.
// No @/home expansion, Unicode path folding, symlinks, hard links, metadata,
// directory traversal, unbounded searches or external operations.
fn builtin(run: &WorkerRun, frame: &Frame) -> Option<Target> {
    let args = frame.args.as_object()?;
    let name = args.get("path")?.as_str()?;
    if name.len() > 4096
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_/.".contains(&b))
        || name.split('/').any(|p| p.is_empty() || p.starts_with('.'))
    {
        return None;
    }
    let edit = match frame.tool.as_str() {
        "builtin:read" => {
            if !args
                .keys()
                .all(|k| matches!(k.as_str(), "path" | "offset" | "limit"))
                || !(1..=200).contains(&args.get("limit")?.as_u64()?)
                || args
                    .get("offset")
                    .is_some_and(|v| !matches!(v.as_u64(), Some(1..=8192)))
            {
                return None;
            }
            false
        }
        "builtin:write" if args.len() == 2 && args.get("content")?.is_string() => true,
        "builtin:edit" if verified_edit(&frame.args) => true,
        _ => return None,
    };
    let path = run.cwd.join(name);
    let parent = path.parent()?;
    git::exact(parent).ok()?;
    if !parent.is_dir() {
        return None;
    }
    let identity = match fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() && m.nlink() == 1 && (edit || m.len() <= 65536) => {
            Some((m.dev(), m.ino(), m.ctime(), m.ctime_nsec()))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound && frame.tool == "builtin:write" => None,
        _ => return None,
    };
    Some(Target {
        path,
        identity,
        edit,
    })
}

fn verified_edit(value: &Value) -> bool {
    fn pair(v: &Value) -> bool {
        v["oldText"].as_str().is_some_and(|s| !s.is_empty()) && v["newText"].is_string()
    }
    match value.as_object().map(|args| args.len()) {
        Some(3) => pair(value),
        Some(2) => value["edits"].as_array().is_some_and(|edits| {
            (1..=64).contains(&edits.len())
                && edits
                    .iter()
                    .all(|v| v.as_object().is_some_and(|a| a.len() == 2) && pair(v))
        }),
        _ => false,
    }
}

fn summary(run: &WorkerRun, frame: &Frame, key: &PermissionProof, secret: &str) -> Option<String> {
    let args = frame.args.to_string();
    // Never echo private launch details. Do not silently truncate a command.
    if frame.tool.contains(secret)
        || args.contains(secret)
        || args.contains(run.data_root.to_str()?)
        || args.contains("SAKTI_PI_")
    {
        return None;
    }
    let label = if matches!(frame.tool.as_str(), "builtin:edit" | "builtin:write") {
        format!("{} {}", frame.tool, frame.args.get("path")?)
    } else {
        format!("{} {args}", frame.tool)
    };
    let text = format!("{label} [sha256:{}]", key.action_sha256);
    (text.len() <= 1024 && !text.chars().any(char::is_control)).then_some(text)
}

async fn decision(
    run: &WorkerRun,
    frame: &Frame,
    events: &mpsc::Sender<WorkerEvent>,
    secret: &str,
) -> Option<bool> {
    let proof = proof(run, frame)?;
    let summary = summary(run, frame, &proof, secret)?;
    let target = builtin(run, frame);
    let (ack, issued) = oneshot::channel();
    let event = if let Some(file) = &target
        && (!file.edit || run.permission_mode == PermissionMode::AcceptEdits)
    {
        WorkerEvent::RequestBuiltin {
            verified: Builtin {
                proof: proof.clone(),
                summary,
                edit: file.edit,
            },
            ack,
        }
    } else {
        WorkerEvent::RequestAction {
            proof: proof.clone(),
            summary,
            ack,
        }
    };
    events.send(event).await.ok()?;
    if !issued.await.ok()? {
        return None;
    }
    let (ack, claimed) = oneshot::channel();
    events
        .send(WorkerEvent::AuthorizeAction { proof, ack })
        .await
        .ok()?;
    let allow = claimed.await.ok()?;
    if allow && target.is_some() && builtin(run, frame) != target {
        // Already claimed: never retry on a different target.
        return None;
    }
    Some(allow)
}

async fn listen(
    listener: UnixListener,
    run: &WorkerRun,
    events: &mpsc::Sender<WorkerEvent>,
    secret: &str,
    pid: &AtomicU32,
) -> Option<()> {
    loop {
        let (mut stream, _) = listener.accept().await.ok()?;
        let creds = stream.peer_cred().ok()?;
        let owner = pid.load(Ordering::Acquire);
        // SAFETY: geteuid has no arguments or memory preconditions.
        if owner <= 1
            || creds.uid() != unsafe { libc::geteuid() }
            || u32::try_from(creds.pid()?).ok()? != owner
        {
            return None;
        }
        let frame = timeout(Duration::from_secs(3), request(&mut stream))
            .await
            .ok()??;
        if frame.secret != secret {
            return None;
        }
        let mut extra = [0_u8; 1];
        let allow = tokio::select! {
            biased;
            // A second frame, EOF or disconnected client abandons the live action.
            _ = stream.read(&mut extra) => return None,
            result = decision(run, &frame, events, secret) => result?,
        };
        let mut bytes = serde_json::to_vec(&Reply {
            version: 1,
            permission_id: &frame.permission_id,
            decision: if allow { "allow" } else { "deny" },
        })
        .ok()?;
        bytes.push(b'\n');
        stream.write_all(&bytes).await.ok()?;
        stream.shutdown().await.ok()?;
    }
}

pub(super) async fn serve(
    port: RestrictedPiPort,
    run: WorkerRun,
    events: mpsc::Sender<WorkerEvent>,
    stop: watch::Receiver<bool>,
) -> Result<(), RunFailure> {
    let (_guard, listener, policy) = Session::prepare(&run).ok_or_else(unsupported)?;
    let secret = policy.secret.clone();
    let pid = AtomicU32::new(0);
    let (cancel, signal) = watch::channel(false);
    let (sender, mut rx) = mpsc::channel(8);
    let child = port(run.clone(), sender, signal, policy);
    let forward = async {
        while let Some(event) = rx.recv().await {
            if let WorkerEvent::Launched(group, _) = &event {
                pid.store(*group, Ordering::Release);
            }
            if events.send(event).await.is_err() {
                break;
            }
        }
    };
    let drive = async {
        let (result, ()) = tokio::join!(child, forward);
        result
    };
    tokio::pin!(drive);
    let code = tokio::select! {
        biased;
        () = git::stopped(stop) => RunErrorCode::Cancelled,
        _ = listen(listener, &run, &events, &secret, &pid) => RunErrorCode::Protocol,
        result = &mut drive => return result,
    };
    // Dropping the listener is not proof the process ended. Let the launch
    // owner stop and reap it, forwarding ReapFailed to preserve capacity.
    cancel.send_replace(true);
    let result = drive.await;
    Err(RunFailure {
        code,
        dispatch: result
            .err()
            .map_or(DispatchState::Dispatched, |e| e.dispatch),
    })
}
