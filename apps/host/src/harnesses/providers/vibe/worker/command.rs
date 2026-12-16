//! One command grant for one managed Full Access Vibe dispatch. Never a
//! network port, a shell wrapper, an MCP registration or a new process tree.
use super::codedb::{
    SERVER_NAME,
    terminal::{BIN, Directory, HELPER, REQUEST, RESPONSE, checked, denied, parent, receive, send},
    worker_server,
};
use serde_json::{Value, json};
use std::{
    env, fs, io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{
            fs::{DirBuilderExt, MetadataExt, symlink},
            net::{UnixDatagram, UnixListener as StdListener},
        },
    },
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
    process::Command,
    sync::oneshot,
    task::JoinHandle,
    time::timeout,
};

const GUIDANCE: &str = "For navigation in this worktree try CodeDB first in Bash: \
    sakti-tool call codedb_context '{\"task\":\"find a definition\"}' or \
    sakti-tool call codedb_search '{\"query\":\"symbol\"}'. If cold, stale or unavailable, \
    use direct reads or scoped literal search. Keep using normal edits and tests. ";

struct Endpoint {
    exe: PathBuf,
    descriptor: Value,
    #[cfg(test)]
    controlled: Option<(PathBuf, PathBuf)>,
}

fn endpoint(data: &Path, tree: &Path) -> Option<Endpoint> {
    #[cfg(test)]
    if let Some(peer) = fixture::lookup(data, tree) {
        return Some(Endpoint {
            exe: PathBuf::from(option_env!("CARGO_BIN_EXE_sakti-host")?)
                .canonicalize()
                .ok()?,
            descriptor: Value::Null,
            controlled: Some((data.to_owned(), peer)),
        });
    }
    let server = worker_server(data, tree)?;
    let args = server.args.get(1..)?;
    let args = args
        .iter()
        .map(|a| a.to_str())
        .collect::<Option<Vec<_>>>()?;
    let descriptor = json!(args);
    if args.len() != 4 || serde_json::to_vec(&descriptor).ok()?.len() > REQUEST {
        return None;
    }
    Some(Endpoint {
        exe: server.command,
        descriptor,
        #[cfg(test)]
        controlled: None,
    })
}

struct Files {
    home: Directory,
    bin: Arc<Directory>,
}

impl Drop for Files {
    fn drop(&mut self) {
        // No recursive deletion or following a replaced private directory.
        for leaf in ["call", "session", HELPER] {
            let _ = fs::remove_file(self.bin.path(leaf));
        }
        let _ = fs::remove_dir(self.home.path(BIN));
    }
}

// Bind now, listen only on arm. A socket listening before dispatch would
// allow a pre-authorization request to sit in its backlog until dispatch.
fn bind(path: &Path) -> io::Result<OwnedFd> {
    let bytes = path.as_os_str().as_encoded_bytes();
    // SAFETY: zero is valid for sockaddr_un. The path fits with a trailing
    // NUL; bind borrows the address for the duration of the syscall only.
    unsafe {
        let mut addr: libc::sockaddr_un = std::mem::zeroed();
        if bytes.len() >= addr.sun_path.len() {
            return Err(denied());
        }
        addr.sun_family = libc::AF_UNIX as _;
        for (dest, byte) in addr.sun_path.iter_mut().zip(bytes) {
            *dest = *byte as _;
        }
        let flags = libc::SOCK_STREAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK;
        let fd = libc::socket(libc::AF_UNIX, flags, 0);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let fd = OwnedFd::from_raw_fd(fd);
        if libc::bind(
            fd.as_raw_fd(),
            (&raw const addr).cast(),
            size_of::<libc::sockaddr_un>() as _,
        ) != 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(fd)
    }
}

struct Pending {
    scoped: bool,
    pid: UnixDatagram,
    socket: OwnedFd,
    bin: Arc<Directory>,
    endpoint: Endpoint,
    exe: fs::Metadata,
    tree: PathBuf,
    operation: String,
}

enum State {
    Pending(Box<Pending>),
    Serving {
        revoked: Arc<AtomicBool>,
        stop: oneshot::Sender<()>,
        task: JoinHandle<()>,
    },
}

pub(super) struct CommandGrant {
    state: Mutex<Option<State>>,
    _files: Files,
}

pub(super) async fn prepare(
    command: &mut Command,
    worker_home: &Path,
    data_root: &Path,
    worktree: &Path,
    operation_id: &str,
    scoped: bool,
) -> Option<CommandGrant> {
    let valid_id = |id: &str| {
        uuid::Uuid::try_parse(id).is_ok_and(|u| {
            u.get_version_num() == 4
                && u.get_variant() == uuid::Variant::RFC4122
                && u.to_string() == id
        })
    };
    let cmd = command.as_std();
    let provider = Path::new(cmd.get_program());
    let configured = |key: &str| cmd.get_envs().find(|(k, _)| *k == key).map(|(_, v)| v);
    if !valid_id(operation_id)
        || !valid_id(worker_home.file_name()?.to_str()?)
        || worker_home.parent()? != data_root.join("harnesses/worker-homes")
        || cmd.get_current_dir()? != worktree
        || configured("VIBE_HOME")?? != worker_home.as_os_str()
        || configured("VIBE_ENABLE_MCP")?? != "false"
        || !provider.is_absolute()
        || !provider.is_file()
        || provider
            .canonicalize()
            .ok()?
            .starts_with(data_root.join("missions"))
    {
        return None;
    }
    let previous = match configured("PATH") {
        Some(explicit) => explicit?.to_owned(),
        None => env::var_os("PATH")?,
    };
    // Do not change provider resolution or inject a relative search path.
    let folder = worker_home.join(BIN);
    let entries = std::iter::once(folder.clone()).chain(env::split_paths(&previous));
    let path = env::join_paths(entries).ok()?;
    let data = data_root.to_owned();
    let tree = worktree.to_owned();
    let check = tokio::task::spawn_blocking(move || endpoint(&data, &tree));
    let endpoint = timeout(Duration::from_secs(2), check).await.ok()?.ok()??;
    let exe = endpoint.exe.metadata().ok()?;
    let home = Directory::open(worker_home).ok()?;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(home.path(BIN))
        .ok()?;
    let Ok(opened) = Directory::open(&folder) else {
        let _ = fs::remove_dir(home.path(BIN));
        return None;
    };
    let bin = Arc::new(opened);
    let files = Files {
        home,
        bin: Arc::clone(&bin),
    };
    symlink(&endpoint.exe, bin.path(HELPER)).ok()?;
    let socket = bind(&bin.path("call")).ok()?;
    let (pid, sender) = UnixDatagram::pair().ok()?;
    pid.set_nonblocking(true).ok()?;
    if pid.as_raw_fd() <= 2 || sender.as_raw_fd() <= 2 {
        return None;
    }
    // Capture only the direct PID from this exact launch, not a provider
    // claim. Both fds are CLOEXEC. Failure disables this optimization only;
    // Tree still owns admission, process group, no-detach policy and reaping.
    // SAFETY: stack data and async-signal-safe Linux calls after fork.
    unsafe {
        command.pre_exec(move || {
            let bytes = libc::getpid().to_ne_bytes();
            libc::send(
                sender.as_raw_fd(),
                bytes.as_ptr().cast(),
                bytes.len(),
                libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
            );
            Ok(())
        });
    }
    command.env("PATH", path);
    let pending = Pending {
        scoped,
        pid,
        socket,
        bin,
        endpoint,
        exe,
        tree: worktree.to_owned(),
        operation: operation_id.to_owned(),
    };
    Some(CommandGrant {
        state: Mutex::new(Some(State::Pending(Box::new(pending)))),
        _files: files,
    })
}

impl CommandGrant {
    pub(super) fn guidance(&self) -> &'static str {
        GUIDANCE
    }

    pub(super) fn arm(&self) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        if matches!(&*state, Some(State::Pending(_)))
            && let Some(State::Pending(pending)) = state.take()
        {
            *state = pending.start().ok();
        }
    }

    fn revoke(&mut self) -> Option<JoinHandle<()>> {
        if let Some(State::Serving {
            revoked,
            stop,
            task,
        }) = self.state.get_mut().ok()?.take()
        {
            revoked.store(true, Ordering::Release);
            let _ = stop.send(());
            return Some(task);
        }
        None
    }

    pub(super) async fn close(mut self) {
        if let Some(mut task) = self.revoke()
            && timeout(Duration::from_secs(2), &mut task).await.is_err()
        {
            task.abort();
            let _ = task.await;
        }
    }
}

impl Drop for CommandGrant {
    fn drop(&mut self) {
        if let Some(task) = self.revoke() {
            task.abort();
        }
    }
}

struct Service {
    scoped: bool,
    revoked: Arc<AtomicBool>,
    leader: i32,
    cgroup: Vec<u8>,
    bin: Arc<Directory>,
    endpoint: Endpoint,
    exe: fs::Metadata,
    tree: PathBuf,
    operation: String,
}

impl Pending {
    fn start(self) -> io::Result<State> {
        let mut bytes = [0; 4];
        let target = fs::metadata(self.bin.path(HELPER))?;
        if self.pid.recv(&mut bytes)? != bytes.len()
            || !self.bin.current()?
            || fs::read_link(self.bin.path(HELPER))? != self.endpoint.exe
            || (target.dev(), target.ino()) != (self.exe.dev(), self.exe.ino())
        {
            return Err(denied());
        }
        let leader = i32::from_ne_bytes(bytes);
        let revoked = Arc::new(AtomicBool::new(false));
        let service = Service {
            scoped: self.scoped,
            revoked: Arc::clone(&revoked),
            leader,
            cgroup: fs::read(format!("/proc/{leader}/cgroup"))?,
            bin: self.bin,
            endpoint: self.endpoint,
            exe: self.exe,
            tree: self.tree,
            operation: self.operation,
        };
        service.owner()?;
        // SAFETY: owned, previously bound, nonblocking AF_UNIX fd.
        if unsafe { libc::listen(self.socket.as_raw_fd(), 4) } != 0 {
            return Err(denied());
        }
        let listener = UnixListener::from_std(StdListener::from(self.socket))?;
        let (stop, stopped) = oneshot::channel();
        let task = tokio::spawn(service.run(listener, stopped));
        Ok(State::Serving {
            revoked,
            stop,
            task,
        })
    }
}

type Session = BufReader<UnixStream>;

impl Service {
    fn owner(&self) -> io::Result<()> {
        // SAFETY: identity checks only. A dead or replaced launch isn't an
        // authority, even if an old socket descriptor still exists.
        if self.revoked.load(Ordering::Acquire)
            || self.leader <= 1
            || parent(self.leader)? != std::process::id() as i32
            || unsafe { libc::getpgid(self.leader) } != self.leader
            || fs::read(format!("/proc/{}/cgroup", self.leader))? != self.cgroup
            || !fs::metadata(format!("/proc/{}/exe", self.leader))?.is_file()
        {
            return Err(denied());
        }
        Ok(())
    }

    fn peer(&self, stream: &UnixStream) -> io::Result<i32> {
        self.owner()?;
        let cred = stream.peer_cred()?;
        let pid = cred.pid().filter(|n| *n > 1).ok_or_else(denied)?;
        let exe = fs::metadata(format!("/proc/{pid}/exe"))?;
        // SAFETY: query only. Neither a copied path nor the same user in a
        // different Worker group is enough to use this command.
        let (uid, group) = unsafe { (libc::geteuid(), libc::getpgid(pid)) };
        if cred.uid() != uid
            || (!self.scoped && group != self.leader)
            || fs::read(format!("/proc/{pid}/cgroup"))? != self.cgroup
            || !fs::read_link(format!("/proc/{pid}/cwd"))?.starts_with(&self.tree)
            || (exe.dev(), exe.ino()) != (self.exe.dev(), self.exe.ino())
        {
            return Err(denied());
        }
        Ok(pid)
    }

    async fn bridge(&self, client: &mut UnixStream) -> io::Result<UnixStream> {
        #[cfg(test)]
        if let Some((data, peer)) = &self.endpoint.controlled {
            let (host, server) = UnixStream::pair()?;
            tokio::spawn(super::codedb::terminal::controlled(
                data.clone(),
                self.tree.clone(),
                peer.clone(),
                server,
            ));
            return Ok(host);
        }
        let helper = self.peer(client)?;
        let path = self.bin.path("session");
        let listener = UnixListener::bind(&path)?;
        send(client, &json!({"start":true})).await?;
        let child = receive(client, 16).await?;
        let (mut stream, _) = listener.accept().await?;
        fs::remove_file(path)?;
        let pid = self.peer(&stream)?;
        if child.as_i64() != Some(i64::from(pid)) || parent(pid)? != helper {
            return Err(denied());
        }
        // Only the selected bridge sees the descriptor. It must reopen
        // the pin and match the original linked worktree's binding stamp.
        send(&mut stream, &self.endpoint.descriptor).await?;
        Ok(stream)
    }

    async fn open(&self, client: &mut UnixStream) -> io::Result<Session> {
        let mut session = BufReader::new(self.bridge(client).await?);
        write(
            &mut session,
            json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{
                "protocolVersion":"2025-11-25","capabilities":{},
                "clientInfo":{"name":"sakti-tool","version":"1"}}}),
        )
        .await?;
        let init = read(&mut session).await?;
        if init["id"] != 0 || init["result"]["serverInfo"]["name"] != SERVER_NAME {
            return Err(denied());
        }
        write(
            &mut session,
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        )
        .await?;
        Ok(session)
    }

    async fn run(self, listener: UnixListener, stopped: oneshot::Receiver<()>) {
        let mut session = None;
        tokio::select! {
            biased;
            _ = stopped => {}
            _ = self.serve(listener, &mut session) => {}
        }
        // Closing the command side cancels even an in-flight MCP call.
        // Wait for serve() to stop and reap the scanner before Tree::reap.
        if let Some(mut session) = session {
            let _ = session.get_mut().shutdown().await;
            let mut bounded = session.take(RESPONSE as u64 + 1);
            let mut sink = tokio::io::sink();
            let drain = tokio::io::copy(&mut bounded, &mut sink);
            let _ = timeout(Duration::from_millis(1500), drain).await;
        }
    }

    async fn serve(&self, listener: UnixListener, session: &mut Option<Session>) -> io::Result<()> {
        let mut seq = 0_u64;
        loop {
            let (mut client, _) = listener.accept().await?;
            if self.peer(&client).is_err() {
                continue;
            }
            let Ok(Ok(frame)) =
                timeout(Duration::from_secs(1), receive(&mut client, REQUEST)).await
            else {
                continue;
            };
            let Ok((tool, args)) = checked(&frame) else {
                continue;
            };
            if self.peer(&client).is_err() {
                continue;
            }
            seq += 1;
            let mut event = Evidence {
                operation: &self.operation,
                seq,
                tool,
                dispatched: false,
                outcome: "cancelled",
            };
            event.record("accepted", "pending");
            if session.is_none() {
                let Ok(Ok(started)) = timeout(Duration::from_secs(4), self.open(&mut client)).await
                else {
                    event.outcome = "unavailable";
                    return Err(denied());
                };
                *session = Some(started);
            }
            self.peer(&client)?;
            let broker = session.as_mut().ok_or_else(denied)?;
            // Exactly one bounded RPC. No replay on timeout or stream loss;
            // never reuse a session with a partially consumed reply.
            let result = tokio::select! {
                biased;
                _ = client.read_u8() => return Err(denied()),
                reply = timeout(Duration::from_secs(14), query(broker, &mut event, args)) => reply,
            };
            let result = match result {
                Ok(Ok(result)) => result,
                other => {
                    event.outcome = if other.is_err() {
                        "timeout"
                    } else {
                        "transport_error"
                    };
                    return Err(denied());
                }
            };
            self.peer(&client)?;
            event.outcome = if result["isError"] == true {
                "tool_error"
            } else {
                "ok"
            };
            drop(event);
            let _ = timeout(Duration::from_secs(1), send(&mut client, &result)).await;
        }
    }
}

async fn write(session: &mut Session, frame: Value) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(&frame)?;
    bytes.push(b'\n');
    session.get_mut().write_all(&bytes).await
}

async fn read(session: &mut Session) -> io::Result<Value> {
    let mut bytes = Vec::new();
    (&mut *session)
        .take(RESPONSE as u64 + 1)
        .read_until(b'\n', &mut bytes)
        .await?;
    if bytes.len() > RESPONSE || !bytes.ends_with(b"\n") {
        return Err(denied());
    }
    let frame: Value = serde_json::from_slice(&bytes)?;
    if frame["jsonrpc"] != "2.0" || frame.get("error").is_some() {
        return Err(denied());
    }
    Ok(frame)
}

async fn query(session: &mut Session, event: &mut Evidence<'_>, args: Value) -> io::Result<Value> {
    write(
        session,
        json!({"jsonrpc":"2.0","id":event.seq,"method":"tools/call",
               "params":{"name":event.tool,"arguments":args}}),
    )
    .await?;
    let mut reply = read(session).await?;
    if reply["method"] == "notifications/sakti/codedbDispatched"
        && reply["params"]["requestId"] == event.seq
    {
        event.dispatched = true;
        event.record("dispatched", "pending");
        reply = read(session).await?;
    }
    if reply["id"] != event.seq
        || !reply["result"]["content"].is_array()
        || !reply["result"]["isError"].is_boolean()
        || (!event.dispatched && reply["result"]["isError"] != true)
    {
        return Err(denied());
    }
    Ok(reply["result"].take())
}

struct Evidence<'a> {
    operation: &'a str,
    seq: u64,
    tool: &'static str,
    dispatched: bool,
    outcome: &'static str,
}

impl Evidence<'_> {
    fn record(&self, phase: &'static str, outcome: &'static str) {
        tracing::info!(
            event = "worker_codedb_call",
            operation_id = self.operation,
            call_id = self.seq,
            tool = self.tool,
            phase = phase,
            dispatched = self.dispatched,
            outcome = outcome,
        );
    }
}

impl Drop for Evidence<'_> {
    fn drop(&mut self) {
        self.record("completed", self.outcome);
    }
}

#[cfg(test)]
#[allow(
    dead_code,
    reason = "Only joined Vibe tests inject a controlled scanner"
)]
pub(crate) mod fixture {
    use super::*;
    use std::collections::BTreeMap;

    type Scope = (PathBuf, PathBuf);
    static PEERS: Mutex<BTreeMap<Scope, PathBuf>> = Mutex::new(BTreeMap::new());

    pub(crate) struct Guard(Scope);

    impl Drop for Guard {
        fn drop(&mut self) {
            PEERS.lock().unwrap().remove(&self.0);
        }
    }

    pub(crate) fn arm(data: &Path, tree: &Path, peer: &Path) -> Guard {
        let scope = (data.to_owned(), tree.to_owned());
        let previous = PEERS.lock().unwrap().insert(scope.clone(), peer.to_owned());
        assert!(previous.is_none());
        Guard(scope)
    }

    pub(super) fn lookup(data: &Path, tree: &Path) -> Option<PathBuf> {
        PEERS
            .lock()
            .ok()?
            .get(&(data.to_owned(), tree.to_owned()))
            .cloned()
    }
}
