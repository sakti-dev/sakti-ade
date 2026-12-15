//! A private MCP JSON-RPC stream. Bind a fresh socket for every launch, not a
//! reusable TCP bearer. Linux SO_PEERCRED + the supervised, non-detachable
//! process group identify the client; the socket pathname is not a credential.
use super::{Grant, READ_REVIEW, Role, Session, exact, schema, strict};
use serde_json::json;
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicI32, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
    process::Command,
    sync::Mutex,
    task::JoinHandle,
    time::timeout,
};
use uuid::Uuid;

const SOCKET: &str = "SAKTI_LIFECYCLE_SOCKET";
const CLI: &str = "sakti-lifecycle";
const MAX: usize = 96 * 1024;

struct Directory(PathBuf);
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Endpoint {
    group: AtomicI32,
    armed: AtomicBool,
    ready: AtomicBool,
    access: Mutex<Option<Session>>,
}

pub(crate) struct Bridge {
    _dir: Directory,
    endpoint: Arc<Endpoint>,
    serving: JoinHandle<()>,
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.endpoint.armed.store(false, Ordering::Release);
        self.serving.abort();
    }
}

impl Bridge {
    // Caller already checked managed Pi integrity or an exact Full Access
    // Worker run. No shell fallback is installed for a read-only invocation.
    pub(in super::super) fn prepare(command: &mut Command, grant: &Arc<Grant>) -> io::Result<Self> {
        let path = Path::new("/tmp").join(format!(".sakti-{}", Uuid::new_v4()));
        fs::DirBuilder::new().mode(0o700).create(&path)?;
        let dir = Directory(path);
        let socket = dir.0.join("mcp");
        let listener = UnixListener::bind(&socket)?;
        if matches!(grant.role, Role::Worker { .. }) {
            let cli = dir.0.join(CLI);
            symlink(std::env::current_exe()?, &cli)?;
            command.env("SAKTI_LIFECYCLE", cli);
        } else {
            let file = dir.0.join("lifecycle.mjs");
            let mut out = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&file)?;
            out.write_all(include_bytes!("pi-lifecycle.mjs"))?;
            out.sync_all()?;
            if grant.is_snapshot() {
                // Fixed Host descriptor, not an MCP discovery capability.
                let tools = schema::catalog(&grant.role);
                if tools.len() != 1 || tools[0]["name"] != READ_REVIEW {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                command.env("SAKTI_PI_REVIEW_SCHEMA", tools[0].to_string());
            }
            command.env("SAKTI_PI_LIFECYCLE_EXTENSION", file);
        }
        command.env(SOCKET, socket);
        let endpoint = Arc::new(Endpoint {
            group: AtomicI32::new(-1),
            armed: AtomicBool::new(false),
            ready: AtomicBool::new(false),
            access: Mutex::new(Some(Session::new(grant, "mcp"))),
        });
        let server = endpoint.clone();
        let serving = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let _ = timeout(Duration::from_secs(30), server.connection(stream)).await;
            }
        });
        Ok(Self {
            _dir: dir,
            endpoint,
            serving,
        })
    }

    pub(crate) fn bind(&self, pid: u32) {
        if let Ok(id) = i32::try_from(pid)
            && id > 1
        {
            self.endpoint.group.store(id, Ordering::Release);
        }
    }

    pub(crate) fn ready(&self) -> bool {
        self.endpoint.ready.load(Ordering::Acquire)
    }

    pub(crate) fn arm(&self) {
        self.endpoint.armed.store(true, Ordering::Release);
    }

    pub(crate) async fn finish(&self) -> Option<String> {
        self.endpoint.armed.store(false, Ordering::Release);
        if self.ready()
            && let Some(session) = self.endpoint.access.lock().await.take()
        {
            return session.finish().await;
        }
        None
    }
}

impl Endpoint {
    fn owns(&self, client: &UnixStream) -> bool {
        let Some(pid) = client.peer_cred().ok().and_then(|c| c.pid()) else {
            return false;
        };
        let group = self.group.load(Ordering::Acquire);
        // SAFETY: gets the supervised process group without signalling a peer.
        pid > 1 && group > 1 && unsafe { libc::getpgid(pid) } == group
    }

    async fn connection(&self, mut stream: UnixStream) -> Option<()> {
        if !self.owns(&stream) {
            return None;
        }
        let (input, mut output) = stream.split();
        let mut reader = BufReader::new(input);
        let mut initialized = false;
        let mut confirmed = false;
        for _ in 0..36 {
            let mut line = Vec::new();
            let n = (&mut reader)
                .take(MAX as u64 + 1)
                .read_until(b'\n', &mut line)
                .await
                .ok()?;
            if n == 0 || n > MAX || line.last() != Some(&b'\n') {
                return None;
            }
            let msg = strict::parse(&line)?;
            if msg["jsonrpc"] != "2.0" {
                return None;
            }
            let method = msg["method"].as_str()?;
            if method == "notifications/initialized" && initialized && msg.get("id").is_none() {
                confirmed = true;
                continue;
            }
            let id = msg.get("id")?;
            if !id.is_string() && !id.is_i64() && !id.is_u64() {
                return None;
            }
            let params = &msg["params"];
            let reference_proposal = method == "tools/call"
                && (params["name"] == super::REFERENCES
                    || (params["name"] == "tool_call"
                        && params["arguments"]["name"] == super::REFERENCES));
            if reference_proposal {
                tracing::debug!(
                    event = "specify_reference_call_received",
                    ready = self.ready.load(Ordering::Acquire),
                    armed = self.armed.load(Ordering::Acquire),
                );
            }
            let result = match method {
                "initialize" if !initialized => {
                    initialized = true;
                    Some(
                        json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}},
                        "serverInfo":{"name":"sakti","version":"1"}}),
                    )
                }
                "ping" if initialized => Some(json!({})),
                "tools/list" if confirmed && (params.is_null() || exact(params, &[])) => {
                    let mut access = self.access.lock().await;
                    let session = access.as_mut()?;
                    if session.grant.is_snapshot() {
                        return None;
                    }
                    if matches!(session.grant.role, Role::Worker { .. })
                        && !self.armed.load(Ordering::Acquire)
                    {
                        return None;
                    }
                    let result = session.invoke(None).await?;
                    Some(json!({"tools":result["tools"],"_meta":{
                        "projects":result["projects"],"exploration_id":result["exploration_id"]}}))
                }
                // The pinned Pi bridge confirms *direct* activation only after
                // checking the exact active names. Listing alone is not proof.
                "_sakti/ready" if confirmed && !self.armed.load(Ordering::Acquire) => {
                    let access = self.access.lock().await;
                    let session = access.as_ref()?;
                    if session.grant.is_snapshot()
                        && (!exact(params, &["names"])
                            || self.ready.load(Ordering::Acquire)
                            || !session.grant.active().await)
                    {
                        return None;
                    }
                    let tools = session.discovery();
                    let names: Vec<_> = tools["tools"]
                        .as_array()?
                        .iter()
                        .map(|t| &t["name"])
                        .collect();
                    if params["names"] != json!(names) {
                        return None;
                    }
                    if names.iter().any(|name| *name == super::REFERENCES) {
                        tracing::debug!(event = "specify_reference_call_tool_ready");
                    }
                    self.ready.store(true, Ordering::Release);
                    Some(json!({}))
                }
                "tools/call" if confirmed && self.armed.load(Ordering::Acquire) => {
                    let mut access = self.access.lock().await;
                    let session = access.as_mut()?;
                    if !exact(params, &["name", "arguments"]) {
                        if params["name"] == READ_REVIEW {
                            session.grant.reject_snapshot_read();
                        }
                        return None;
                    }
                    if !matches!(session.grant.role, Role::Worker { .. })
                        && !self.ready.load(Ordering::Acquire)
                    {
                        return None;
                    }
                    self.ready.store(true, Ordering::Release);
                    session
                        .invoke(Some((params["name"].as_str()?, &params["arguments"])))
                        .await
                        .map(|body| {
                            json!({"content":[{"type":"text","text":body.to_string()}],
                            "structuredContent":body,"isError":body.get("error").is_some()})
                        })
                }
                _ => None,
            };
            let reply = match result {
                Some(value) => json!({"jsonrpc":"2.0","id":id,"result":value}),
                None => {
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32602,"message":"Inactive or invalid Sakti tool"}})
                }
            };
            output
                .write_all(format!("{reply}\n").as_bytes())
                .await
                .ok()?;
            if reference_proposal {
                tracing::debug!(
                    event = "specify_reference_call_replied",
                    accepted =
                        reply["result"]["structuredContent"]["pendingTurnCompletion"] == true,
                );
            }
        }
        Some(())
    }
}

// Narrow terminal client. Only the pre-existing Full Access Worker gets this
// executable. No HTTP startup, configuration, cwd or SQLite access.
pub(crate) async fn entry() -> Option<ExitCode> {
    let exe = std::env::args_os().next()?;
    if Path::new(&exe).file_name()? != CLI {
        return None;
    }
    let ok = matches!(
        timeout(Duration::from_secs(35), client()).await,
        Ok(Some(()))
    );
    Some(if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

async fn client() -> Option<()> {
    if std::env::args_os().len() != 1 {
        return None;
    }
    let mut wire = Vec::new();
    io::stdin()
        .take(MAX as u64 + 1)
        .read_to_end(&mut wire)
        .ok()?;
    if wire.len() > MAX {
        return None;
    }
    let call = strict::parse(&wire)?;
    let (method, params) = if exact(&call, &[]) {
        ("tools/list", json!({}))
    } else if exact(&call, &["name", "arguments"]) {
        ("tools/call", call)
    } else {
        return None;
    };
    let mut stream = UnixStream::connect(address()?).await.ok()?;
    for msg in [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2025-06-18","clientInfo":{"name":"sakti-worker","version":"1"},"capabilities":{}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":method,"params":params}),
    ] {
        stream.write_all(format!("{msg}\n").as_bytes()).await.ok()?;
    }
    let mut lines = BufReader::new(stream.take(512 * 1024)).lines();
    let _ = lines.next_line().await.ok()??;
    let reply = strict::parse(lines.next_line().await.ok()??.as_bytes())?;
    if reply["id"] != 2 || reply.get("error").is_some() {
        return None;
    }
    let result = &reply["result"];
    println!("{}", result.get("structuredContent").unwrap_or(result));
    Some(())
}

// Managed Pi's Full Access shell is already permitted. Its trusted preload
// strips *all* SAKTI_ and credential variables from children; keep that rule.
// The private directory on this command's PATH contains only the Host client
// and socket. The address alone never authorizes a call.
pub(crate) struct WorkerLink {
    grant: Arc<Grant>,
    bridge: Bridge,
}

impl Drop for WorkerLink {
    fn drop(&mut self) {
        self.grant.revoke();
    }
}

impl WorkerLink {
    pub(crate) async fn prepare(
        command: &mut Command,
        root: &Path,
        cwd: &Path,
        op: &str,
        selection: &sakti_protocol::AgentSelection,
    ) -> Option<Self> {
        let grant = super::worker(root, cwd, op).await?;
        if &grant.selection != selection || selection.configuration.agent_id != "pi" {
            return None;
        }
        let path = command
            .as_std()
            .get_envs()
            .find(|(key, _)| *key == "PATH")?
            .1?
            .to_owned();
        let bridge = Bridge::prepare(command, &grant).ok()?;
        let path = std::env::join_paths(
            std::iter::once(bridge._dir.0.clone()).chain(std::env::split_paths(&path)),
        )
        .ok()?;
        command
            .env_remove("SAKTI_LIFECYCLE")
            .env_remove(SOCKET)
            .env("PATH", path);
        Some(Self { grant, bridge })
    }
    pub(crate) fn revoke(&self) {
        self.grant.revoke();
    }
    pub(crate) fn arm(&self, pid: u32) {
        self.bridge.bind(pid);
        self.bridge.arm();
    }
    pub(crate) async fn finish(&self) -> Option<String> {
        self.bridge.finish().await
    }
}

fn address() -> Option<PathBuf> {
    if let Some(addr) = std::env::var_os(SOCKET) {
        return Some(addr.into());
    }
    let path = std::env::var_os("PATH")?;
    let dir = std::env::split_paths(&path).next()?;
    if dir.parent() != Some(Path::new("/tmp"))
        || !dir.file_name()?.to_str()?.starts_with(".sakti-")
        || fs::read_link(dir.join(CLI)).ok()? != std::env::current_exe().ok()?
    {
        return None;
    }
    Some(dir.join("mcp"))
}
