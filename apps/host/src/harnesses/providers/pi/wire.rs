//! Bounded JSONL transport shared by the Pi role adapters.
use sakti_runtime_contract::RunErrorCode as E;
use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

const FRAME_LIMIT: usize = 1024 * 1024;

#[derive(Default)]
pub(crate) struct Budget {
    frames: usize,
    bytes: usize,
}

impl Budget {
    pub(crate) async fn read(
        &mut self,
        output: &mut (impl AsyncBufRead + Unpin),
    ) -> Result<Vec<u8>, E> {
        self.frames += 1;
        let mut line = Vec::new();
        loop {
            let block = output.fill_buf().await.map_err(|_| E::Protocol)?;
            if block.is_empty() {
                return Err(E::Protocol);
            }
            let newline = block.iter().position(|byte| *byte == b'\n');
            let count = newline.unwrap_or(block.len());
            self.bytes += count + usize::from(newline.is_some());
            if self.frames > 16384
                || self.bytes > 16 * FRAME_LIMIT
                || line.len() + count > FRAME_LIMIT
            {
                return Err(E::ReplyTooLarge);
            }
            line.extend_from_slice(&block[..count]);
            output.consume(count + usize::from(newline.is_some()));
            if newline.is_some() {
                return Ok(line);
            }
        }
    }
}

pub(crate) async fn send(input: &mut (impl AsyncWrite + Unpin), value: &Value) -> Result<(), E> {
    let mut bytes = serde_json::to_vec(value).map_err(|_| E::Protocol)?;
    if bytes.len() > FRAME_LIMIT {
        return Err(E::UnsupportedConfiguration);
    }
    bytes.push(b'\n');
    input.write_all(&bytes).await.map_err(|_| E::Protocol)
}

pub(crate) fn error(value: &Value) -> E {
    let message = value.as_str().unwrap_or_default().to_ascii_lowercase();
    if [
        "no api key",
        "authentication failed",
        "unauthorized",
        "invalid api key",
    ]
    .iter()
    .any(|hint| message.contains(hint))
    {
        E::AuthRequired
    } else {
        E::Protocol
    }
}
