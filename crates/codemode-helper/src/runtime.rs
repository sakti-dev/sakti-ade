use crate::{
    deadline::DeadlineState,
    ipc::*,
    state::Kind,
    vm::{self, Reply},
};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::SeqCst},
        mpsc as sync_pipe,
    },
};
use tokio::{
    io::{AsyncRead, AsyncWrite, BufReader},
    sync::{Semaphore, mpsc},
};

struct AbortOnDrop(Arc<DeadlineState>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.aborted.store(true, SeqCst);
    }
}

/// One eval, one VM, one terminal frame. No JS handle crosses the thread boundary.
/// Keep stdin alive through Finished; premature EOF is an explicit cancellation.
pub async fn execute_session<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    reader: R,
    mut writer: W,
) -> Result<(), String> {
    let mut reader = BufReader::new(reader);
    let Some(HostToHelper::Eval {
        code,
        catalog_meta,
        store_snapshot,
        limits,
    }) = read_frame(&mut reader).await.map_err(|e| e.to_string())?
    else {
        return Err("expected initial eval".into());
    };
    if limits.memory_limit_bytes == 0 || limits.stack_limit_bytes == 0 {
        return Err("zero VM memory/stack limit disables containment".into());
    }
    let stack = limits
        .stack_limit_bytes
        .checked_add(4 * 1024 * 1024)
        .ok_or("invalid JS stack limit")?;
    let deadline = Arc::new(DeadlineState::new(limits.timeout_ms));
    let _cancel = AbortOnDrop(deadline.clone());
    // Actual bounded bytes are charged independently of count. A malicious or
    // broken Host cannot accumulate arbitrary parsed buffers in the reply queue.
    let bytes = Arc::new(Semaphore::new(32 * 1024 * 1024));
    let (replies, rx) = sync_pipe::channel();
    let wake_pending = Arc::new(AtomicBool::new(false));
    let (outgoing, mut frames) = mpsc::channel(2);
    let (done, finished) = tokio::sync::oneshot::channel();
    let clock = deadline.clone();
    let _worker = std::thread::Builder::new()
        .name("sakti-quickjs".into())
        .stack_size(stack)
        .spawn(move || {
            let result = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| e.to_string())
                .and_then(|rt| {
                    rt.block_on(vm::run_eval(
                        code,
                        catalog_meta,
                        store_snapshot,
                        limits,
                        clock,
                        rx,
                        outgoing,
                    ))
                });
            let _ = done.send(result);
        })
        .map_err(|e| e.to_string())?;

    let visible = RefCell::new(BTreeMap::new());
    // One persistent reader future: selecting against writes must never discard
    // a partially consumed line. Control frames cannot queue unbounded wakeups.
    let read = async {
        loop {
            let frame: Option<HostToHelper> =
                read_frame(&mut reader).await.map_err(|e| e.to_string())?;
            let (id, kind, body) = match frame {
                None | Some(HostToHelper::Abort { .. }) => {
                    let reason = match frame {
                        Some(HostToHelper::Abort { reason }) if !reason.is_empty() => reason
                            .chars()
                            .filter(|c| !c.is_control())
                            .take(2048)
                            .collect(),
                        Some(_) => String::from("Host aborted execution"),
                        None => String::from("Host closed stdin"),
                    };
                    let _ = deadline.reason.set(reason);
                    deadline.aborted.store(true, SeqCst);
                    vm::wake(&replies, &wake_pending);
                    return std::future::pending::<Result<(), String>>().await;
                }
                Some(HostToHelper::PauseDeadline) => {
                    if !visible.borrow().is_empty() {
                        deadline.pause();
                        vm::wake(&replies, &wake_pending);
                    }
                    continue;
                }
                Some(HostToHelper::ResumeDeadline) => {
                    deadline.resume();
                    // At most one wake token regardless of the control frame rate.
                    vm::wake(&replies, &wake_pending);
                    continue;
                }
                Some(HostToHelper::Eval { .. }) => return Err("duplicate eval".into()),
                Some(HostToHelper::ToolResult { call_id, outcome }) => {
                    (call_id, Kind::Tool, encode(&outcome))
                }
                Some(HostToHelper::DiscoveryResult { call_id, outcome }) => {
                    (call_id, Kind::Discovery, encode(&outcome))
                }
            };
            if visible.borrow_mut().remove(&id) != Some(kind) {
                return Err("reply has no matching outstanding request".into());
            }
            if visible.borrow().is_empty() {
                deadline.resume();
            }
            let body = body.map_err(|e| e.to_string())?;
            let permit = bytes
                .clone()
                .try_acquire_many_owned((body.len() + 128) as u32)
                .map_err(|_| "Host reply backlog exceeds byte limit")?;
            // The VM may have settled and dropped its receiver while a legitimate
            // final answer to an unawaited call was already on the wire.
            let _ = replies.send(Reply::Result(id, body, permit));
        }
    };
    let write = async {
        while let Some(frame) = frames.recv().await {
            let _ = match &frame {
                HelperToHost::ToolCall { call_id, .. } => {
                    visible.borrow_mut().insert(*call_id, Kind::Tool)
                }
                HelperToHost::DiscoveryCall { call_id, .. } => {
                    visible.borrow_mut().insert(*call_id, Kind::Discovery)
                }
                HelperToHost::Finished(_) => unreachable!("VM returns Finished separately"),
            };
            write_frame(&mut writer, &frame)
                .await
                .map_err(|e| e.to_string())?;
        }
        let result = finished
            .await
            .map_err(|_| "VM worker stopped without a result")??;
        write_frame(&mut writer, &HelperToHost::Finished(result))
            .await
            .map_err(|e| e.to_string())
    };
    tokio::select! {
        biased;
        result = write => result,
        result = read => result,
    }
}
