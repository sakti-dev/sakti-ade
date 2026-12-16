//! The operation owns the connection. Neither PID, group nor stdout state
//! is an alternate source of cleanup authority.
use super::{Arc, Duration, E, Instant, Phase, Rpc, Tree, WorkerEvent, WorkerRun, client};
use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt},
    process::ChildStderr,
    sync::oneshot,
    time::{sleep, timeout, timeout_at},
};

pub(super) fn drain(mut stream: ChildStderr) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        // No retained transcript. Keep draining after the first chunk so a
        // verbose runner cannot deadlock behind a full diagnostic pipe.
        let mut scratch = [0u8; 8192];
        while let Ok(n) = stream.read(&mut scratch).await {
            if n == 0 {
                break;
            }
        }
    })
}

pub(super) async fn reclaim(mut tree: Arc<Tree>) -> Option<Tree> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match Arc::try_unwrap(tree) {
            Ok(owned) => return Some(owned),
            Err(shared) if Instant::now() < deadline => tree = shared,
            Err(_) => return None,
        }
        sleep(Duration::from_millis(10)).await;
    }
}

pub(super) async fn cleanup(tree: Tree, run: &WorkerRun) -> bool {
    if !matches!(
        timeout(Duration::from_secs(20), tree.reap()).await,
        Ok(Ok(()))
    ) {
        return false;
    }
    let root = run.data_root.clone();
    let op = run.operation_id.clone();
    matches!(
        tokio::task::spawn_blocking(move || {
            crate::harnesses::worker_scope_proven_empty(&root, &op)
        })
        .await,
        Ok(Ok(Some(true)))
    )
}

impl Rpc<'_> {
    pub(crate) fn codex_mcp(&self) -> Value {
        self.lifecycle.map_or_else(
            || serde_json::json!({}),
            super::toolkits::mcp::Bridge::descriptor,
        )
    }

    pub(crate) fn configured_codex(&self) -> bool {
        self.codex_login
    }

    pub(crate) fn codex_io(&mut self) -> client::Wire<'_> {
        client::Wire {
            input: &mut self.input,
            output: &mut self.output,
        }
    }

    pub(crate) async fn codex_dispatch(
        &mut self,
        client: &mut client::Client,
        cwd: &std::path::Path,
        params: Value,
    ) -> Result<(), E> {
        if self.sent || self.scoped_op.is_none() {
            return Err(E::Protocol);
        }
        if let Some(native) = &mut self.native
            && std::mem::replace(&mut native.phase, Phase::Closed) != Phase::Granted
        {
            return Err(E::Protocol);
        }
        self.membership().await?;
        self.active()?;
        let (ack, accepted) = oneshot::channel();
        let slot = timeout_at(self.first, self.events.reserve())
            .await
            .map_err(|_| E::Timeout)?
            .map_err(|_| E::Cancelled)?;
        // The journal can commit even if the acknowledgement is lost.
        // Preserve uncertainty starting at handoff, while withholding every
        // byte of turn/start until the Host positively accepts the dispatch.
        self.sent = true;
        slot.send(WorkerEvent::Dispatch(ack));
        let wait = timeout_at(self.first, accepted);
        tokio::pin!(wait);
        loop {
            tokio::select! {
                biased;
                _ = self.output.fill_buf() => {
                    if Instant::now() >= self.first {
                        return Err(E::Timeout);
                    }
                    timeout_at(self.first, client.before_dispatch(&mut self.codex_io()))
                        .await.map_err(|_| E::Timeout)??;
                }
                result = &mut wait => {
                    result.map_err(|_| E::Timeout)?.map_err(|_| E::Cancelled)?;
                    break;
                }
            }
        }
        self.membership().await?;
        self.active()?;
        if let Some(bridge) = self.lifecycle {
            if !bridge.ready() {
                return Err(E::PolicyUnsupported);
            }
            bridge.arm();
        }
        let mut io = client::Wire {
            input: &mut self.input,
            output: &mut self.output,
        };
        let text = client
            .turn(&mut io, params, &mut self.cancel, None, || {
                #[cfg(test)]
                crate::worker_execution::conformance::sent();
            })
            .await?;
        // Codex often links to an edited file using the absolute worktree.
        // Publish it relative to the assigned checkout. The common output
        // guard still rejects other Host-private paths and credentials.
        let cwd = cwd.to_str().ok_or(E::Protocol)?;
        self.visible(&Value::String(text.replace(cwd, ".")))
    }
}
