//! Frames are UTF-8 JSON followed by LF. EOF between frames is distinct from truncation.
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{collections::BTreeMap, io};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

pub const MAX_IPC_FRAME_BYTES: usize = 8 * 1024 * 1024;
pub const DEFAULT_MEMORY_LIMIT_BYTES: usize = 128 * 1024 * 1024;
pub const DEFAULT_STACK_LIMIT_BYTES: usize = 512 * 1024;
pub const DEFAULT_MAX_CONCURRENT_CALLS: usize = 16;
pub const DEFAULT_MAX_TOTAL_CALLS: usize = 128;
pub const DEFAULT_MAX_EMITTED_BYTES: usize = 4 * 1024 * 1024;
pub const DEFAULT_MAX_EMITTED_ITEMS: usize = 10_000;
pub const DEFAULT_MAX_STORE_VALUE_BYTES: usize = 256 * 1024;
pub const DEFAULT_MAX_STORE_TOTAL_BYTES: usize = 1024 * 1024;
pub const DEFAULT_TIMEOUT_MS: u64 = 60_000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HostToHelper {
    Eval {
        code: String,
        catalog_meta: CatalogMeta,
        store_snapshot: BTreeMap<String, Value>,
        limits: RuntimeLimits,
    },
    ToolResult {
        call_id: u64,
        outcome: ToolOutcome,
    },
    DiscoveryResult {
        call_id: u64,
        outcome: DiscoveryOutcome,
    },
    PauseDeadline,
    ResumeDeadline,
    Abort {
        reason: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HelperToHost {
    ToolCall {
        call_id: u64,
        name: String,
        args: Value,
    },
    DiscoveryCall {
        call_id: u64,
        args: Vec<Value>,
    },
    Finished(ExecutionResult),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CatalogMeta {
    pub tools: Vec<String>,
    pub namespaces: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RuntimeLimits {
    pub timeout_ms: u64,
    pub memory_limit_bytes: usize,
    pub stack_limit_bytes: usize,
    pub max_concurrent_calls: usize,
    pub max_total_calls: usize,
    pub max_emitted_bytes: usize,
    pub max_emitted_items: usize,
    pub max_store_value_bytes: usize,
    pub max_store_total_bytes: usize,
}

impl Default for RuntimeLimits {
    fn default() -> Self {
        Self {
            timeout_ms: DEFAULT_TIMEOUT_MS,
            memory_limit_bytes: DEFAULT_MEMORY_LIMIT_BYTES,
            stack_limit_bytes: DEFAULT_STACK_LIMIT_BYTES,
            max_concurrent_calls: DEFAULT_MAX_CONCURRENT_CALLS,
            max_total_calls: DEFAULT_MAX_TOTAL_CALLS,
            max_emitted_bytes: DEFAULT_MAX_EMITTED_BYTES,
            max_emitted_items: DEFAULT_MAX_EMITTED_ITEMS,
            max_store_value_bytes: DEFAULT_MAX_STORE_VALUE_BYTES,
            max_store_total_bytes: DEFAULT_MAX_STORE_TOTAL_BYTES,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ToolOutcome {
    Ok {
        value: Value,
    },
    Err {
        code: String,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        details: Option<Value>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DiscoveryOutcome {
    Ok { text: String },
    Err { message: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum FinishStatus {
    Completed,
    Failed,
    TimedOut,
    Stalled,
    Aborted,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ConsoleEntry {
    pub level: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StoreDelta {
    pub set: BTreeMap<String, Value>,
    pub delete: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ScriptErrorInfo {
    pub code: String,
    pub message: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ExecutionResult {
    pub status: FinishStatus,
    pub items: Vec<String>,
    pub console: Vec<ConsoleEntry>,
    pub store_writes: Option<StoreDelta>,
    pub error: Option<ScriptErrorInfo>,
    pub duration_ms: u64,
}

fn invalid(s: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s.into())
}

pub async fn read_frame<R: AsyncBufRead + Unpin, F: DeserializeOwned>(
    reader: &mut R,
) -> io::Result<Option<F>> {
    let mut data = Vec::new();
    loop {
        let buf = reader.fill_buf().await?;
        if buf.is_empty() {
            return if data.is_empty() {
                Ok(None)
            } else {
                Err(invalid("truncated IPC frame"))
            };
        }
        let end = buf.iter().position(|&b| b == b'\n');
        let n = end.unwrap_or(buf.len());
        if n > MAX_IPC_FRAME_BYTES - data.len() {
            return Err(invalid("IPC frame exceeds 8 MiB"));
        }
        data.extend_from_slice(&buf[..n]);
        reader.consume(n + usize::from(end.is_some()));
        if end.is_some() {
            return serde_json::from_slice(&data)
                .map(Some)
                .map_err(|e| invalid(e.to_string()));
        }
    }
}

pub(crate) fn encode<T: Serialize>(frame: &T) -> io::Result<Vec<u8>> {
    struct Capped(Vec<u8>);
    impl io::Write for Capped {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if bytes.len() > MAX_IPC_FRAME_BYTES - self.0.len() {
                return Err(invalid("IPC frame exceeds 8 MiB"));
            }
            self.0.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut data = Capped(Vec::new());
    serde_json::to_writer(&mut data, frame)?;
    Ok(data.0)
}

pub async fn write_frame<W: AsyncWrite + Unpin, F: Serialize>(
    writer: &mut W,
    frame: &F,
) -> io::Result<()> {
    let mut data = encode(frame)?;
    data.push(b'\n');
    writer.write_all(&data).await?;
    writer.flush().await
}
