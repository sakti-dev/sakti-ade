//! One ephemeral upstream scanner per checkout. Each generation starts from
//! an empty HOME and a fresh immutable source view, never an inherited index.
use super::{
    Failure, PIN, Result, SERVER_NAME, isolation,
    schema::Call,
    scope::Scope,
    view::{Lease, Manifest},
};
use serde_json::{Value, json};
use std::{os::fd::AsRawFd, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::oneshot,
    time::{sleep, timeout},
};

pub(super) const DEADLINE: Duration = Duration::from_secs(12);
const RESPONSE: usize = 512 * 1024;
const REVISION: &str = "2025-06-18";

pub(super) struct Broker {
    scope: Option<Scope>,
    active: Option<Backend>,
}

impl Broker {
    pub(super) fn new(scope: Option<Scope>) -> Self {
        Self {
            scope,
            active: None,
        }
    }

    pub(super) async fn stop(&mut self) {
        if let Some(mut active) = self.active.take() {
            // kill_on_drop and parent-death SIGKILL also cover aborted futures.
            let _ = timeout(Duration::from_secs(1), active.child.kill()).await;
        }
    }

    pub(super) async fn call(
        &mut self,
        call: Call,
        dispatched: Option<oneshot::Sender<()>>,
    ) -> Result<String> {
        if let Some(active) = self.active.as_ref() {
            let scope = self.scope.as_ref().ok_or(Failure::Unavailable)?;
            if active.lease.capture(scope, false).await? != active.manifest {
                self.stop().await;
            }
        }
        let scope = self.scope.as_ref().ok_or(Failure::Unavailable)?;
        if self.active.is_none() {
            let lease = Lease::acquire(scope)?;
            let manifest = lease.capture(scope, true).await?;
            call.check_paths(&manifest)?;
            let active = self.active.insert(Backend::start(scope, lease, manifest)?);
            active.initialize().await?;
        }
        let active = self.active.as_mut().ok_or(Failure::Unavailable)?;
        call.check_paths(&active.manifest)?;
        let text = active.tool(call.name, call.args, dispatched).await?;
        // Includes rechecking .git, current linked checkout, pin, the ignore
        // inventory, file identities and bytes, even for global symbol queries.
        if active.lease.capture(scope, false).await? != active.manifest {
            return Err(Failure::Stale);
        }
        Ok(text)
    }
}

struct Backend {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    lease: Lease,
    manifest: Manifest,
    seq: u64,
}

fn command(scope: &Scope, lease: &Lease) -> Result<Command> {
    // The controlled endpoint is injected by Rust tests, never by argv,
    // environment, configuration or the production descriptor parser.
    #[cfg(test)]
    if let Some(peer) = &scope.peer {
        let mut cmd = Command::new(peer);
        isolation::local(&mut cmd);
        return Ok(cmd);
    }
    // Execute the exact file checked at entry. The fd is closed on exec.
    let mut cmd = Command::new(format!("/proc/self/fd/{}", scope.pin.as_raw_fd()));
    isolation::pin(&mut cmd, &scope.pin, &lease.source(), &lease.home())?;
    Ok(cmd)
}

impl Backend {
    fn start(scope: &Scope, lease: Lease, manifest: Manifest) -> Result<Self> {
        scope.verify()?;
        let source = lease.source();
        let home = lease.home();
        let mut child = command(scope, &lease)?
            .current_dir(&source)
            .env_clear()
            .env("HOME", &home)
            .env("PATH", "/dev/null")
            .env("CODEDB_NO_TELEMETRY", "1")
            .env("CODEDB_NO_CLI_DAEMON", "1")
            .env("CODEDB_ALLOW_TEMP", "1")
            .env("CODEDB_TOOLS_PROFILE", "full")
            .env("CODEDB_MCP_LEAN", "1")
            .arg(&source)
            .args(["mcp", "--no-telemetry", "--config-file"])
            .arg(home.join("config"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let input = child.stdin.take().ok_or(Failure::Unavailable)?;
        let output = BufReader::new(child.stdout.take().ok_or(Failure::Unavailable)?);
        Ok(Self {
            child,
            input,
            output,
            lease,
            manifest,
            seq: 0,
        })
    }

    async fn send(&mut self, frame: Value) -> Result<()> {
        let mut bytes = serde_json::to_vec(&frame).map_err(|_| Failure::Unavailable)?;
        bytes.push(b'\n');
        self.input.write_all(&bytes).await?;
        self.input.flush().await?;
        Ok(())
    }

    async fn request(
        &mut self,
        method: &str,
        params: Value,
        dispatched: Option<oneshot::Sender<()>>,
    ) -> Result<Value> {
        self.seq += 1;
        self.send(json!({"jsonrpc":"2.0","id":self.seq,"method":method,"params":params}))
            .await?;
        // Only a flushed user query counts. Scanner initialization, status
        // polling, a prompt, a CLI exit, and schema validation do not.
        if let Some(sent) = dispatched {
            let _ = sent.send(());
        }
        let mut bytes = Vec::new();
        (&mut self.output)
            .take(RESPONSE as u64 + 1)
            .read_until(b'\n', &mut bytes)
            .await?;
        if bytes.len() > RESPONSE || !bytes.ends_with(b"\n") {
            return Err(Failure::Unavailable);
        }
        let mut frame: Value = serde_json::from_slice(&bytes).map_err(|_| Failure::Unavailable)?;
        if frame["jsonrpc"] != "2.0"
            || frame["id"] != self.seq
            || frame.get("error").is_some()
            || frame.get("method").is_some()
            || !frame["result"].is_object()
        {
            return Err(Failure::Unavailable);
        }
        Ok(frame["result"].take())
    }

    async fn initialize(&mut self) -> Result<()> {
        let init = self
            .request(
                "initialize",
                json!({
                    "protocolVersion":REVISION, "capabilities":{},
                    "clientInfo":{"name":"sakti-worker","version":"1"}
                }),
                None,
            )
            .await?;
        if init["protocolVersion"] != REVISION
            || init["serverInfo"]["name"] != SERVER_NAME
            || init["serverInfo"]["version"] != PIN
            || !init["capabilities"]["tools"].is_object()
        {
            return Err(Failure::Unavailable);
        }
        self.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
            .await?;
        // The pin serves MCP before its scan completes. A "ready" phase
        // alone can precede the first scan or describe an empty index.
        for _ in 0..60 {
            let status = self.tool("codedb_status", json!({}), None).await?;
            if status.lines().any(|line| line.trim() == "scan: ready")
                && status.lines().any(|line| {
                    line.trim()
                        .strip_prefix("outlines:")
                        .and_then(|count| count.trim().parse::<usize>().ok())
                        .is_some_and(|count| count > 0)
                })
            {
                return Ok(());
            }
            sleep(Duration::from_millis(100)).await;
        }
        Err(Failure::Cold)
    }

    async fn tool(
        &mut self,
        name: &str,
        args: Value,
        dispatched: Option<oneshot::Sender<()>>,
    ) -> Result<String> {
        let result = self
            .request(
                "tools/call",
                json!({"name":name,"arguments":args}),
                dispatched,
            )
            .await?;
        if result
            .get("isError")
            .is_some_and(|v| v.as_bool() != Some(false))
        {
            return Err(Failure::Unavailable);
        }
        // No resource links, embedded files, extra metadata, server-supplied
        // tool instructions or upstream error details cross this boundary.
        let blocks = result["content"].as_array().ok_or(Failure::Unavailable)?;
        let [block] = blocks.as_slice() else {
            return Err(Failure::Unavailable);
        };
        if block["type"] != "text" {
            return Err(Failure::Unavailable);
        }
        let text = block["text"].as_str().ok_or(Failure::Unavailable)?;
        if text.len() > 128 * 1024 {
            return Err(Failure::Unavailable);
        }
        let source = self.lease.source();
        let root = source.to_str().ok_or(Failure::Scope)?;
        let private = source
            .parent()
            .and_then(|p| p.to_str())
            .ok_or(Failure::Scope)?;
        Ok(text.replace(root, ".").replace(private, "[private]"))
    }
}
