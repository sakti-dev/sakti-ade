//! Terminate MCP here. No provider frame, capability, root or request ID is
//! ever passed through to the indexer. Accept one bounded call at a time.
use super::{
    Failure, PIN, Result, SERVER_NAME,
    backend::{Broker, DEADLINE},
    schema::{self, Call},
    scope::Scope,
};
use serde_json::{Value, json};
use std::{io, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    sync::{mpsc, oneshot},
    time::timeout,
};

const FRAME: u64 = 64 * 1024;
const LATEST: &str = "2025-11-25";
type Frames = mpsc::Receiver<Option<Value>>;

async fn read(input: impl AsyncRead + Unpin, queue: mpsc::Sender<Option<Value>>) {
    let mut input = BufReader::new(input);
    loop {
        let mut bytes = Vec::new();
        match (&mut input)
            .take(FRAME + 1)
            .read_until(b'\n', &mut bytes)
            .await
        {
            Ok(0) | Err(_) => break,
            Ok(n) if n as u64 > FRAME || !bytes.ends_with(b"\n") => {
                let _ = queue.send(None).await;
                break;
            }
            Ok(_) => {
                if queue
                    .send(serde_json::from_slice(&bytes).ok())
                    .await
                    .is_err()
                {
                    break;
                }
            }
        }
    }
}

fn error(id: &Value, code: i32, msg: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":msg}})
}

fn success(id: &Value, result: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":result})
}

fn tool_reply(id: &Value, result: Result<String>) -> Value {
    let failed = result.is_err();
    let text = result.unwrap_or_else(|reason| {
        let code = match reason {
            Failure::Unavailable => "unavailable",
            Failure::Busy => "busy",
            Failure::Cold => "index_not_ready",
            Failure::Stale => "scope_changed",
            Failure::Scope => "path_denied",
            Failure::Timeout => "timeout",
        };
        format!("codedb_{code}: use permitted direct reads or scoped literal search.")
    });
    success(
        id,
        json!({"isError":failed,"content":[{"type":"text","text":text}]}),
    )
}

enum Message {
    Ignore,
    Cancel(Value),
    Reply(Value),
    Call(Value, Call),
}

#[derive(Default)]
struct Session {
    initialized: bool,
}

impl Session {
    fn message(&mut self, frame: Option<Value>) -> Message {
        use Message::{Cancel, Ignore, Reply};
        let Some(f) = frame else {
            return Reply(error(&Value::Null, -32700, "Parse error"));
        };
        if f["jsonrpc"] != "2.0"
            || !f["method"].is_string()
            || f.get("result").is_some()
            || f.get("error").is_some()
        {
            return Reply(error(&Value::Null, -32600, "Invalid request"));
        }
        let method = f["method"].as_str().unwrap_or_default();
        let params = &f["params"];
        let Some(id) = f.get("id") else {
            // In particular notifications/roots/list_changed cannot change scope.
            return if method == "notifications/cancelled" {
                Cancel(params["requestId"].clone())
            } else {
                Ignore
            };
        };
        if !(id.is_i64() || id.is_u64() || id.as_str().is_some_and(|s| s.len() <= 256)) {
            return Reply(error(&Value::Null, -32600, "Invalid request"));
        }
        if f.get("params").is_some() && !params.is_object() {
            return Reply(error(id, -32602, "Invalid parameters"));
        }
        let result = match method {
            "ping" => json!({}),
            "initialize" if !self.initialized => {
                let Some(requested) = params["protocolVersion"].as_str() else {
                    return Reply(error(id, -32602, "Missing protocolVersion"));
                };
                if ["roots", "rootUri", "rootPath", "project"]
                    .iter()
                    .any(|k| params.get(*k).is_some())
                {
                    return Reply(error(id, -32602, "Fixed worktree"));
                }
                let revision = match requested {
                    "2024-11-05" | "2025-03-26" | "2025-06-18" => requested,
                    _ => LATEST,
                };
                self.initialized = true;
                json!({"protocolVersion":revision,"capabilities":{"tools":{"listChanged":false}},
                       "serverInfo":{"name":SERVER_NAME,"version":PIN}})
            }
            "tools/list" if self.initialized => json!({"tools":schema::list()}),
            "tools/call" if self.initialized => {
                return match Call::parse(params) {
                    Some(call) => Message::Call(id.clone(), call),
                    None => Reply(error(id, -32602, "CodeDB tool or arguments not allowed")),
                };
            }
            _ => return Reply(error(id, -32601, "Method not available")),
        };
        Reply(success(id, result))
    }
}

async fn send(out: &mut (impl AsyncWrite + Unpin), frame: Value) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(&frame)?;
    bytes.push(b'\n');
    timeout(Duration::from_secs(2), async {
        out.write_all(&bytes).await?;
        out.flush().await
    })
    .await?
}

async fn run(
    frames: &mut Frames,
    out: &mut (impl AsyncWrite + Unpin),
    broker: &mut Broker,
    command: bool,
) -> io::Result<()> {
    let mut session = Session::default();
    loop {
        let frame = match timeout(Duration::from_secs(60), frames.recv()).await {
            Err(_) => {
                if !command {
                    broker.stop().await;
                }
                continue;
            }
            Ok(None) => return Ok(()),
            Ok(Some(frame)) => frame,
        };
        let (id, call) = match session.message(frame) {
            Message::Call(id, call) => (id, call),
            Message::Reply(reply) => {
                send(out, reply).await?;
                continue;
            }
            _ => continue,
        };
        // Only the private command session reports dispatch, not the Pi
        // stdio protocol. This signal comes from the scanner write itself.
        let (sent, mut receipt) = oneshot::channel();
        let mut pending = command;
        let notice = || {
            json!({"jsonrpc":"2.0","method":"notifications/sakti/codedbDispatched",
                   "params":{"requestId":id}})
        };
        let result = {
            let request = broker.call(call, command.then_some(sent));
            let mut current = Box::pin(timeout(DEADLINE, request));
            loop {
                tokio::select! {
                    biased;
                    ack = &mut receipt, if pending => {
                        pending = false;
                        if ack.is_ok() {
                            send(out, notice()).await?;
                        }
                    }
                    result = &mut current => {
                        // A buffered reply can complete in the very same poll.
                        if pending && receipt.try_recv().is_ok() {
                            send(out, notice()).await?;
                        }
                        break Some(result.unwrap_or(Err(Failure::Timeout)));
                    }
                    packet = frames.recv() => {
                        let Some(packet) = packet else { return Ok(()) };
                        match session.message(packet) {
                            Message::Cancel(request) if request == id => break None,
                            Message::Reply(reply) => send(out, reply).await?,
                            Message::Call(other, _) => send(out, tool_reply(&other, Err(Failure::Busy))).await?,
                            _ => {}
                        }
                    }
                }
            }
        };
        if !matches!(result, Some(Ok(_))) {
            // Never reuse a half-consumed response after error or cancellation.
            broker.stop().await;
        }
        if let Some(result) = result {
            send(out, tool_reply(&id, result)).await?;
        }
    }
}

pub(super) async fn serve(
    scope: Option<Scope>,
    command: bool,
    input: impl AsyncRead + Send + Unpin + 'static,
    mut output: impl AsyncWrite + Unpin,
) -> io::Result<()> {
    let (queue, mut frames) = mpsc::channel(8);
    let reader = tokio::spawn(read(input, queue));
    let mut broker = Broker::new(scope);
    let result = run(&mut frames, &mut output, &mut broker, command).await;
    reader.abort();
    broker.stop().await;
    result
}
