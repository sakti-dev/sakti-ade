use std::{
    env, fs,
    future::Future,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use sakti_protocol::{PlanTurn, PlanTurnErrorCode as Code};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout, Command},
    sync::watch,
    time::{Instant, timeout_at},
};

use super::{private_dir, store::Store};

const FRAME_LIMIT: usize = 1024 * 1024;
const REPLY_LIMIT: usize = 32 * 1024;
const SETUP_TIME: Duration = Duration::from_secs(15);
const PROMPT_TIME: Duration = Duration::from_secs(180);

#[derive(Clone)]
pub(super) struct Harness {
    executable: PathBuf,
    cwd: PathBuf,
    home: PathBuf,
}

impl Harness {
    pub(super) fn new(root: &Path) -> Result<Self, String> {
        let executable = env::var_os("SAKTI_VIBE_ACP_BIN").map_or_else(
            || root.join("harnesses/mistral-vibe/3.2.1/.venv/bin/vibe-acp"),
            PathBuf::from,
        );
        if !executable.is_absolute() {
            return Err("SAKTI_VIBE_ACP_BIN must be an absolute path".into());
        }
        let cwd = root.join("plan-cwd");
        let home = root.join("vibe-home");
        for path in [&cwd, &home] {
            private_dir(path)
                .map_err(|error| format!("Could not create dedicated Plan directories: {error}"))?;
        }
        Ok(Self {
            executable,
            cwd,
            home,
        })
    }
}

pub(super) async fn run(
    harness: Harness,
    store: Store,
    turn: PlanTurn,
    mut stop: watch::Receiver<bool>,
) {
    let result = execute(&harness, &store, &turn, &mut stop).await;
    let error = result.err();
    if let Some(code) = error {
        tracing::warn!(event = "plan_turn_ended", request_id = %turn.request_id, ?code);
    }
    if store.finish(turn.request_id.clone(), error).await.is_err() {
        tracing::error!(event = "plan_finish_store_failed", request_id = %turn.request_id);
    }
}

async fn execute(
    harness: &Harness,
    store: &Store,
    turn: &PlanTurn,
    stop: &mut watch::Receiver<bool>,
) -> Result<(), Code> {
    let history = store.context().await.map_err(|_| Code::HarnessFailed)?;
    let mut prompt = Vec::with_capacity(2);
    if !history.is_empty() {
        let messages = history
            .into_iter()
            .flat_map(|(user, assistant)| {
                [
                    json!({"role": "user", "text": user}),
                    json!({"role": "assistant", "text": assistant}),
                ]
            })
            .collect::<Vec<_>>();
        prompt.push(json!({
            "type": "text",
            "text": format!("Prior conversation (JSON):\n{}", Value::Array(messages)),
        }));
    }
    prompt.push(json!({"type": "text", "text": turn.user_text}));
    if *stop.borrow() {
        return Err(Code::HostInterrupted);
    }
    let home = harness.home.clone();
    tokio::task::spawn_blocking(move || configure_profile(&home))
        .await
        .map_err(|_| Code::HarnessFailed)?
        .map_err(|_| Code::HarnessFailed)?;
    if *stop.borrow() {
        return Err(Code::HostInterrupted);
    }
    let mut command = Command::new(&harness.executable);
    // Vibe's ACP session can replace the denylist. The allowlist matches no tool
    // names and still applies when that happens. Pin both above user config.
    for (key, _) in env::vars_os() {
        if key.to_str().is_some_and(|key| {
            [
                "VIBE_ENABLED_TOOLS",
                "VIBE_DISABLED_TOOLS",
                "VIBE_ENABLE_CONNECTORS",
                "VIBE_ENABLE_MCP",
            ]
            .iter()
            .any(|name| key.eq_ignore_ascii_case(name))
        }) {
            command.env_remove(key);
        }
    }
    let mut child = command
        .current_dir(&harness.cwd)
        .env("VIBE_HOME", &harness.home)
        .env("VIBE_ENABLED_TOOLS", r#"["re:^$"]"#)
        .env("VIBE_DISABLED_TOOLS", r#"["*"]"#)
        .env("VIBE_ENABLE_CONNECTORS", "false")
        .env("VIBE_ENABLE_MCP", "false")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| match error.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied => Code::HarnessUnavailable,
            _ => Code::HarnessFailed,
        })?;
    let result = match (child.stdin.take(), child.stdout.take()) {
        (Some(input), Some(output)) => {
            let mut rpc = Rpc {
                input,
                output: BufReader::new(output),
                stop,
            };
            rpc.exchange(&harness.cwd, prompt, store, &turn.request_id)
                .await
        }
        _ => Err(Code::HarnessFailed),
    };
    // kill() sends termination and waits, including when the child already exited.
    if child.kill().await.is_err() && child.wait().await.is_err() {
        return Err(Code::HarnessFailed);
    }
    result
}

fn configure_profile(home: &Path) -> io::Result<()> {
    let path = home.join("config.toml");
    let source = match fs::read_to_string(&path) {
        Ok(source) => source,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    let mut config = source
        .parse::<toml_edit::DocumentMut>()
        .map_err(io::Error::other)?;
    let mut enabled = toml_edit::Array::new();
    enabled.push("re:^$");
    config["enabled_tools"] = toml_edit::value(enabled);
    let mut disabled = toml_edit::Array::new();
    disabled.push("*");
    config["disabled_tools"] = toml_edit::value(disabled);
    config["enable_connectors"] = toml_edit::value(false);
    config["enable_mcp"] = toml_edit::value(false);
    let updated = config.to_string();
    if updated == source {
        return Ok(());
    }

    let temporary = home.join(".sakti-config.toml.tmp");
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    // A previous abrupt Host exit can leave this private staging file behind.
    match fs::remove_file(&temporary) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut file = options.open(&temporary)?;
    file.write_all(updated.as_bytes())?;
    file.sync_all()?;
    fs::rename(temporary, path)
}

struct Rpc<'a> {
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    stop: &'a mut watch::Receiver<bool>,
}

impl Rpc<'_> {
    async fn exchange(
        &mut self,
        cwd: &Path,
        prompt: Vec<Value>,
        store: &Store,
        id: &str,
    ) -> Result<(), Code> {
        let init = self
            .request(
                1,
                "initialize",
                json!({
                    "protocolVersion": 1,
                    "clientCapabilities": {},
                    "clientInfo": {"name": "sakti-host", "version": env!("CARGO_PKG_VERSION")}
                }),
                SETUP_TIME,
            )
            .await?;
        if init["protocolVersion"].as_u64() != Some(1) {
            return Err(Code::HarnessFailed);
        }
        let cwd = cwd.to_str().ok_or(Code::HarnessFailed)?;
        let session = self
            .request(
                2,
                "session/new",
                json!({"cwd": cwd, "mcpServers": []}),
                SETUP_TIME,
            )
            .await?;
        let session_id = session["sessionId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or(Code::HarnessFailed)?;
        let deadline = Instant::now() + PROMPT_TIME;
        self.send_request(
            3,
            "session/prompt",
            json!({"sessionId": session_id, "prompt": prompt}),
            deadline,
        )
        .await?;

        let mut reply_bytes = 0;
        let mut nonblank = false;
        loop {
            let message = self.receive(deadline).await?;
            if let Some(result) = self.handle(&message, 3, deadline).await? {
                return if nonblank && result["stopReason"] == "end_turn" {
                    Ok(())
                } else {
                    Err(Code::HarnessFailed)
                };
            }
            let params = &message["params"];
            let update = &params["update"];
            if message.get("id").is_none()
                && message["method"] == "session/update"
                && params["sessionId"] == session_id
                && update["sessionUpdate"] == "agent_message_chunk"
                && update["content"]["type"] == "text"
            {
                let text = update["content"]["text"]
                    .as_str()
                    .ok_or(Code::HarnessFailed)?;
                reply_bytes += text.len();
                if reply_bytes > REPLY_LIMIT {
                    return Err(Code::ReplyTooLarge);
                }
                nonblank |= !text.trim().is_empty();
                if !text.is_empty() {
                    // Never cancel a dispatched SQLite write; observe shutdown/deadline
                    // at the next I/O boundary, after this chunk is durable.
                    store
                        .append(id, text)
                        .await
                        .map_err(|_| Code::HarnessFailed)?;
                }
            }
        }
    }

    async fn request(
        &mut self,
        id: u64,
        method: &str,
        params: Value,
        duration: Duration,
    ) -> Result<Value, Code> {
        let deadline = Instant::now() + duration;
        self.send_request(id, method, params, deadline).await?;
        loop {
            let message = self.receive(deadline).await?;
            if let Some(result) = self.handle(&message, id, deadline).await? {
                return Ok(result);
            }
        }
    }

    async fn send_request(
        &mut self,
        id: u64,
        method: &str,
        params: Value,
        deadline: Instant,
    ) -> Result<(), Code> {
        self.send(
            json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
            deadline,
        )
        .await
    }

    async fn send(&mut self, message: Value, deadline: Instant) -> Result<(), Code> {
        let mut frame = serde_json::to_vec(&message).map_err(|_| Code::HarnessFailed)?;
        frame.push(b'\n');
        let input = &mut self.input;
        bounded(self.stop, deadline, async {
            input
                .write_all(&frame)
                .await
                .map_err(|_| Code::HarnessFailed)
        })
        .await
    }

    async fn receive(&mut self, deadline: Instant) -> Result<Value, Code> {
        bounded(self.stop, deadline, read_frame(&mut self.output)).await
    }

    async fn handle(
        &mut self,
        message: &Value,
        expected: u64,
        deadline: Instant,
    ) -> Result<Option<Value>, Code> {
        if message["jsonrpc"] != "2.0" {
            return Err(Code::HarnessFailed);
        }
        if let Some(method) = message.get("method") {
            let method = method.as_str().ok_or(Code::HarnessFailed)?;
            if let Some(id) = message.get("id") {
                if !id.is_string() && !id.is_i64() && !id.is_u64() {
                    return Err(Code::HarnessFailed);
                }
                let response = if method == "session/request_permission" {
                    json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": {"outcome": "cancelled"}}})
                } else {
                    json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "Method not supported"}})
                };
                self.send(response, deadline).await?;
            }
            return Ok(None);
        }
        if message["id"].as_u64() != Some(expected) {
            return Err(Code::HarnessFailed);
        }
        match (message.get("result"), message.get("error")) {
            (Some(result), None) => Ok(Some(result.clone())),
            (None, Some(error)) if error["code"].as_i64() == Some(-32000) => {
                Err(Code::HarnessAuthRequired)
            }
            _ => Err(Code::HarnessFailed),
        }
    }
}

async fn bounded<T>(
    stop: &mut watch::Receiver<bool>,
    deadline: Instant,
    io: impl Future<Output = Result<T, Code>>,
) -> Result<T, Code> {
    if *stop.borrow() {
        return Err(Code::HostInterrupted);
    }
    if Instant::now() >= deadline {
        return Err(Code::HarnessTimeout);
    }
    tokio::select! {
        biased;
        _ = stop.changed() => Err(Code::HostInterrupted),
        result = timeout_at(deadline, io) => result.map_err(|_| Code::HarnessTimeout)?,
    }
}

async fn read_frame(output: &mut BufReader<ChildStdout>) -> Result<Value, Code> {
    let mut frame = Vec::new();
    loop {
        let bytes = output.fill_buf().await.map_err(|_| Code::HarnessFailed)?;
        if bytes.is_empty() {
            return Err(Code::HarnessFailed);
        }
        let newline = bytes.iter().position(|byte| *byte == b'\n');
        let payload = newline.unwrap_or(bytes.len());
        if frame.len() + payload > FRAME_LIMIT {
            return Err(Code::HarnessFailed);
        }
        frame.extend_from_slice(&bytes[..payload]);
        output.consume(payload + usize::from(newline.is_some()));
        if newline.is_some() {
            return serde_json::from_slice(&frame).map_err(|_| Code::HarnessFailed);
        }
    }
}
