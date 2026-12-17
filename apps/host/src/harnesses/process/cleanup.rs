//! A one-shot owner preallocated *before* provider launch. A Tokio JoinHandle
//! can be aborted before its first poll; this lane is independent of both the
//! adapter future and runtime shutdown. The Scope's strong lease excludes
//! concurrent startup reconciliation until this job actually finishes.
use super::{Code, Running, Scope, Tree, scopes::uncertain};
use std::{
    io,
    path::Path,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use tokio::{
    process::{Child, Command},
    runtime::Handle,
    sync::oneshot,
};

type ResultRx = oneshot::Receiver<Result<(), Code>>;
pub(super) struct Owner {
    send: mpsc::Sender<Running>,
    result: ResultRx,
}

impl Owner {
    pub(super) fn launch(cmd: Command, root: &Path, operation: Option<&str>) -> Result<Tree, Code> {
        // Linux PDEATHSIG follows the *creating thread*. A transient
        // spawn_blocking thread must not be the provider's lifetime owner.
        // Reserve this thread before creating even an unbound receipt.
        let runtime = Handle::try_current().map_err(|_| Code::Unavailable)?;
        let (root, operation) = (root.to_owned(), operation.map(str::to_owned));
        let (return_tree, take_tree) = mpsc::sync_channel(1);
        let (send, receive) = mpsc::channel::<Running>();
        let (done, result) = oneshot::channel();
        thread::Builder::new()
            .name("worker-scope-owner".into())
            .spawn(move || {
                let tree = {
                    let _enter = runtime.enter();
                    let owner = Self { send, result };
                    Scope::begin(&root, operation.as_deref(), true)
                        .map_err(|_| Code::Cancelled)
                        .and_then(|scope| scope.ok_or(Code::PolicyUnsupported))
                        .and_then(|scope| Tree::launch(cmd, Some(scope), Some(owner), false))
                };
                // Losing the receiver drops the returned Tree, which submits
                // back to this same, unbounded one-shot cleanup channel.
                let _ = return_tree.send(tree);
                if let Ok(job) = receive.recv() {
                    let result = reap(job).map_err(|_| Code::Cancelled);
                    let _ = done.send(result);
                }
            })
            .map_err(|_| Code::Unavailable)?;
        take_tree.recv().unwrap_or(Err(Code::Cancelled))
    }

    pub(super) fn submit(self, job: Running) -> Result<ResultRx, Code> {
        // Loss of the lane drops kill_on_drop's direct handle, never the
        // operation receipt. Only a fully reconciled lease can set empty.
        self.send.send(job).map_err(|_| Code::Cancelled)?;
        Ok(self.result)
    }
}

fn reap(mut job: Running) -> io::Result<()> {
    let scope = job.scope.take().ok_or_else(uncertain)?;
    // Drop local streams, not the direct child. Stop the verified scope and
    // wait on the actual Child even on a failed manager observation. There
    // is no signal or wait by group on this route.
    drop(job.child.stdin.take());
    drop(job.child.stdout.take());
    drop(job.child.stderr.take());
    scope.close_worker(|| wait_direct(&mut job.child))
}

fn wait_direct(child: &mut Child) -> io::Result<()> {
    // A prior wait() by the protocol returns a cached exit. If the manager
    // failed, only Tokio's still-owned direct child may be stopped here.
    if child.try_wait()?.is_some() {
        return Ok(());
    }
    if let Err(error) = child.start_kill()
        && child.try_wait()?.is_none()
    {
        return Err(error);
    }
    let end = Instant::now() + Duration::from_secs(2);
    while child.try_wait()?.is_none() {
        if Instant::now() >= end {
            return Err(uncertain());
        }
        thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}
