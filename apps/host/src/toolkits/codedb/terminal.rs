//! Private Vibe command transport. The caller can supply a tool and a JSON
//! object, never a connection, destination, scope, or executable. The Host
//! owns the session; the first admitted helper starts it *inside* the existing
//! Worker process group and cgroup. No daemon, shell wrapper or new scope.
use super::{from_args, protocol, schema::Call, scope, socket};
use serde_json::{Value, json};
use std::{
    env,
    ffi::OsString,
    fs::{self, File},
    io::{self, Read, Write},
    os::{
        fd::{AsFd, AsRawFd},
        unix::{
            fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixStream, unix::pipe},
    time::timeout,
};

pub(crate) const HELPER: &str = "sakti-tool";
pub(crate) const BIN: &str = "sakti-codedb";
pub(crate) const REQUEST: usize = 16 * 1024;
pub(crate) const RESPONSE: usize = 1024 * 1024;
const BRIDGE: &str = "--internal-vibe-codedb-session";

pub(crate) fn denied() -> io::Error {
    io::Error::other("CodeDB command unavailable")
}

// Pin the directory descriptor across connect/bind. This also works for a
// long Host data root exceeding sockaddr_un.sun_path.
pub(crate) struct Directory(File, PathBuf);

impl Directory {
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        let dir = File::options()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let pinned = Self(dir, path.to_owned());
        if !pinned.current()? {
            return Err(denied());
        }
        Ok(pinned)
    }

    pub(crate) fn current(&self) -> io::Result<bool> {
        let m = self.0.metadata()?;
        let named = self.1.symlink_metadata()?;
        // SAFETY: read-only user identity.
        Ok(scope::safe_directory(&self.1)
            && (m.dev(), m.ino()) == (named.dev(), named.ino())
            && m.mode() & 0o077 == 0
            && m.uid() == unsafe { libc::geteuid() })
    }

    pub(crate) fn path(&self, name: &str) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}/{}", self.0.as_raw_fd(), name))
    }
}

// Length frames are only for command/Host control. The scanner-facing
// protocol is the ordinary, closed-schema MCP endpoint.
pub(crate) async fn send(stream: &mut UnixStream, v: &Value) -> io::Result<()> {
    let bytes = serde_json::to_vec(v)?;
    if bytes.len() > RESPONSE {
        return Err(denied());
    }
    stream.write_u32(bytes.len() as u32).await?;
    stream.write_all(&bytes).await
}

pub(crate) async fn receive(stream: &mut UnixStream, max: usize) -> io::Result<Value> {
    let n = stream.read_u32().await? as usize;
    if n == 0 || n > max {
        return Err(denied());
    }
    let mut buf = vec![0; n];
    stream.read_exact(&mut buf).await?;
    serde_json::from_slice(&buf).map_err(|_| denied())
}

pub(crate) fn checked(value: &Value) -> io::Result<(&'static str, Value)> {
    if value.as_object().is_none_or(|o| o.len() != 2) || !value["arguments"].is_object() {
        return Err(denied());
    }
    let call = Call::parse(value).ok_or_else(denied)?;
    Ok((call.name, call.args))
}

pub(crate) fn parent(pid: i32) -> io::Result<i32> {
    fs::read_to_string(format!("/proc/{pid}/status"))?
        .lines()
        .find_map(|s| s.strip_prefix("PPid:")?.trim().parse().ok())
        .ok_or_else(denied)
}

async fn connect(bin: &Path, name: &str) -> io::Result<UnixStream> {
    let dir = Directory::open(bin)?;
    if fs::read_link(dir.path(HELPER))? != env::current_exe()? {
        return Err(denied());
    }
    let stream = UnixStream::connect(dir.path(name)).await?;
    let peer = stream.peer_cred()?;
    // SAFETY: query only. Tree's unreaped group leader is the direct
    // provider child of the Host which owns both private listeners.
    let (group, uid) = unsafe { (libc::getpgrp(), libc::geteuid()) };
    if group < 2 || peer.uid() != uid || peer.pid() != Some(parent(group)?) {
        return Err(denied());
    }
    Ok(stream)
}

async fn input(arg: &OsString) -> io::Result<Value> {
    let bytes = if arg == "-" {
        let source = File::from(io::stdin().as_fd().try_clone_to_owned()?);
        let kind = source.metadata()?.file_type();
        let mut bytes = Vec::new();
        let max = REQUEST as u64 + 1;
        if kind.is_fifo() {
            pipe::Receiver::from_file(source)?
                .take(max)
                .read_to_end(&mut bytes)
                .await?;
        } else if kind.is_socket() {
            socket(source)?.take(max).read_to_end(&mut bytes).await?;
        } else if kind.is_file() {
            source.take(max).read_to_end(&mut bytes)?;
        } else {
            return Err(denied());
        }
        bytes
    } else {
        arg.as_encoded_bytes().to_vec()
    };
    if bytes.len() > REQUEST {
        return Err(denied());
    }
    serde_json::from_slice(&bytes).map_err(|_| denied())
}

async fn output(result: Value) -> io::Result<bool> {
    let ok = !result["isError"].as_bool().ok_or_else(denied)?;
    let mut bytes = serde_json::to_vec(&result)?;
    bytes.push(b'\n');
    let mut out = File::from(io::stdout().as_fd().try_clone_to_owned()?);
    let kind = out.metadata()?.file_type();
    if kind.is_fifo() {
        pipe::Sender::from_file(out)?.write_all(&bytes).await?;
    } else if kind.is_socket() {
        socket(out)?.write_all(&bytes).await?;
    } else {
        out.write_all(&bytes)?;
    }
    Ok(ok)
}

fn bin() -> io::Result<PathBuf> {
    let path = env::var_os("PATH").ok_or_else(denied)?;
    let exe = env::current_exe()?;
    // A Python environment may prepend its own bin. Do not resolve a
    // different executable or send requests to a repository-provided helper.
    env::split_paths(&path)
        .find(|p| {
            p.is_absolute()
                && p.file_name().is_some_and(|name| name == BIN)
                && fs::read_link(p.join(HELPER)).is_ok_and(|target| target == exe)
        })
        .ok_or_else(denied)
}

async fn invoke(args: &[OsString]) -> io::Result<bool> {
    let [verb, name, arg] = args else {
        return Err(denied());
    };
    if verb != "call" {
        return Err(denied());
    }
    let name = name.to_str().ok_or_else(denied)?;
    let request = json!({"name":name, "arguments":input(arg).await?});
    checked(&request)?;
    if serde_json::to_vec(&request)?.len() > REQUEST {
        return Err(denied());
    }
    let dir = bin()?;
    let mut stream = connect(&dir, "call").await?;
    send(&mut stream, &request).await?;
    let mut response = receive(&mut stream, RESPONSE).await?;
    if response == json!({"start":true}) {
        // No inherited terminal, model credentials or project configuration.
        // Deliberately leave the bridge in this very group: after this CLI
        // invocation exits, Tree's Linux subreaper adopts it. It reads only
        // the Host stream; disconnect is EOF and Tree::reap is the backstop.
        // Execute this exact image, not a possibly repointed PATH entry.
        let mut session = Command::new("/proc/self/exe");
        session
            .arg(BRIDGE)
            .env_clear()
            .env("PATH", &dir)
            .env("TOKIO_WORKER_THREADS", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // SAFETY: only a Linux syscall in the forked child. Do not pass
        // inherited provider descriptors (including credential handles).
        unsafe {
            session.pre_exec(|| {
                if libc::syscall(libc::SYS_close_range, 3_u32, u32::MAX, 4_u32) != 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        #[allow(clippy::zombie_processes, reason = "Reaped by the owning Worker Tree")]
        let child = session.spawn()?;
        send(&mut stream, &json!(child.id())).await?;
        response = receive(&mut stream, RESPONSE).await?;
        drop(child);
    }
    output(response).await
}

async fn bridge() -> io::Result<()> {
    let (stream, scope) = timeout(Duration::from_secs(4), async {
        let mut stream = connect(&bin()?, "session").await?;
        let values = receive(&mut stream, REQUEST).await?;
        let args = values
            .as_array()
            .ok_or_else(denied)?
            .iter()
            .map(|v| v.as_str().map(OsString::from).ok_or_else(denied))
            .collect::<io::Result<Vec<_>>>()?;
        let scope = from_args(&args)?;
        Ok::<_, io::Error>((stream, scope))
    })
    .await??;
    let (input, output) = stream.into_split();
    protocol::serve(scope, true, input, output).await
}

pub(super) async fn entry() -> Option<ExitCode> {
    let mut argv = env::args_os();
    let program = argv.next()?;
    let args: Vec<_> = argv.collect();
    let ok = if Path::new(&program).file_name().is_some_and(|n| n == HELPER) {
        matches!(
            timeout(Duration::from_secs(20), invoke(&args)).await,
            Ok(Ok(true))
        )
    } else if args.first().is_some_and(|arg| arg == BRIDGE) {
        args.len() == 1 && bridge().await.is_ok()
    } else {
        return None;
    };
    Some(if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

#[cfg(test)]
pub(crate) async fn controlled(
    data: PathBuf,
    tree: PathBuf,
    peer: PathBuf,
    stream: UnixStream,
) -> io::Result<()> {
    let scope = scope::Scope::controlled(&data, &tree, peer).ok();
    let (rx, tx) = stream.into_split();
    protocol::serve(scope, true, rx, tx).await
}
