//! Separate action-capable Pi boundary. The Plan/Specify/Verify no-tools
//! wrapper and the Host's before/after Git ledger checks remain unchanged.
mod launch;
mod rpc;

use crate::{
    builds::git,
    harnesses::{Harnesses, ProcessTree as Tree},
    worker_execution::{WorkerEvent, WorkerPort, WorkerRun},
    worker_runtime_contract::{
        Enforcement, Mode, ModeCapability, PiRestriction, ProviderCapability, Resume,
    },
};
use launch::Launch;
use rpc::Rpc;
use sakti_runtime_contract::{DispatchState, RunErrorCode as E, RunFailure};
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::{mpsc, watch},
    task::spawn_blocking,
    time::timeout,
};

pub(crate) fn capabilities(harnesses: &Harnesses) -> ProviderCapability {
    let ready = launch::installed(harnesses).is_some();
    ProviderCapability {
        agent_id: "pi".into(),
        ready,
        modes: vec![ModeCapability {
            mode: Mode::FullAccess,
            enforcement: Enforcement::Native,
            restart_on_change: true,
            pending_action_resume: Resume::NoPendingAction,
        }],
        blocker: (!ready).then(|| "runtime_unavailable".into()),
    }
}

pub(crate) fn managed(harnesses: Harnesses) -> WorkerPort {
    Arc::new(move |run, events, stop| {
        Box::pin(run_managed(harnesses.clone(), run, events, stop, None))
    })
}

fn failure(code: E, uncertain: bool) -> RunFailure {
    RunFailure {
        code,
        dispatch: if uncertain {
            DispatchState::Dispatched
        } else {
            DispatchState::NotDispatched
        },
    }
}

struct Session<'a> {
    harnesses: Harnesses,
    run: WorkerRun,
    launch: Arc<Launch>,
    restriction: Option<PiRestriction>,
    events: &'a mpsc::Sender<WorkerEvent>,
    stop: &'a watch::Receiver<bool>,
}

impl Session<'_> {
    async fn drive(&self, tree: &mut Tree, rpc: &mut Rpc) -> Result<String, E> {
        let pid = tree.child.id().ok_or(E::Protocol)?;
        if pid <= 1 || unsafe { libc::getpgid(pid as i32) } != pid as i32 {
            return Err(E::PolicyUnsupported);
        }
        let policy = self.restriction.as_ref();
        let state = timeout(Duration::from_secs(12), async {
            tree.verify()?;
            rpc.gate(self.events, Some(pid)).await?;
            tree.verify()?;
            let state = rpc.configure(&self.run).await?;
            // The installation may have changed while Pi initialized. Check
            // again off the async executor, using the same Host-owned locator.
            let h = self.harnesses.clone();
            let launch = self.launch.clone();
            if !spawn_blocking(move || launch.still_installed(&h))
                .await
                .map_err(|_| E::Unavailable)?
            {
                return Err(E::Unavailable);
            }
            self.launch.verify(&self.run, policy, pid)?;
            tree.verify()?;
            rpc.gate(self.events, None).await?;
            tree.verify()?;
            self.launch.verify(&self.run, policy, pid)?;
            if *self.stop.borrow() || self.stop.has_changed().is_err() {
                return Err(E::Cancelled);
            }
            Ok(state)
        })
        .await
        .map_err(|_| E::Timeout)??;
        let text = rpc.turn(&self.launch, state).await?;
        // After agent_settled and fresh idle-state evidence, require clean
        // EOF and process exit. A late frame is not a second, implicit turn.
        timeout(Duration::from_secs(2), async {
            rpc.close().await?;
            if !tree.child.wait().await.map_err(|_| E::Protocol)?.success() {
                return Err(E::Protocol);
            }
            Ok(())
        })
        .await
        .map_err(|_| E::Timeout)??;
        Ok(text)
    }

    async fn supervise(&self, tree: &mut Tree) -> Result<String, RunFailure> {
        let (Some(input), Some(output)) = (tree.child.stdin.take(), tree.child.stdout.take())
        else {
            return Err(failure(E::Protocol, true));
        };
        let mut rpc = Rpc::new(input, output);
        let result = tokio::select! {
            biased;
            () = git::stopped(self.stop.clone()) => Err(E::Cancelled),
            () = self.events.closed() => Err(E::Cancelled),
            result = timeout(Duration::from_secs(180), self.drive(tree, &mut rpc)) =>
                result.unwrap_or(Err(E::Timeout)),
        };
        if result.is_err() && rpc.uncertain && rpc.input.is_some() {
            rpc.abort().await;
            drop(rpc.input.take());
            let _ = timeout(Duration::from_millis(350), tree.child.wait()).await;
        }
        result.map_err(|code| failure(code, rpc.uncertain))
    }
}

pub(crate) async fn run_managed(
    harnesses: Harnesses,
    run: WorkerRun,
    events: mpsc::Sender<WorkerEvent>,
    stop: watch::Receiver<bool>,
    restriction: Option<PiRestriction>,
) -> Result<(), RunFailure> {
    let pre = |code| failure(code, false);
    let prepare = move || {
        let (launch, command) = Launch::prepare(&harnesses, &run, restriction.as_ref())?;
        Ok::<_, E>((launch, command, harnesses, run, restriction))
    };
    let (launch, command, harnesses, run, restriction) = tokio::select! {
        biased;
        () = git::stopped(stop.clone()) => return Err(pre(E::Cancelled)),
        () = events.closed() => return Err(pre(E::Cancelled)),
        result = timeout(Duration::from_secs(12), spawn_blocking(prepare)) => {
            result.map_err(|_| pre(E::Timeout))?
                .map_err(|_| pre(E::Unavailable))?.map_err(pre)?
        }
    };
    if *stop.borrow() || stop.has_changed().is_err() {
        return Err(pre(E::Cancelled));
    }
    let session = Session {
        harnesses,
        run,
        launch: Arc::new(launch),
        restriction,
        events: &events,
        stop: &stop,
    };
    let mut tree = Tree::managed(
        command,
        &session.run.data_root,
        Some(&session.run.operation_id),
    )
    .map_err(pre)?;
    let group = tree.child.id();
    let result = session.supervise(&mut tree).await;
    let reaped = matches!(
        timeout(Duration::from_secs(4), tree.reap()).await,
        Ok(Ok(()))
    );
    if !reaped || !group.is_some_and(group_gone) {
        // Failure to send is not evidence of cleanup. If the Host queue is
        // blocked its own outer watchdog retains the reservation.
        let _ = events.send(WorkerEvent::ReapFailed).await;
        return Err(failure(E::Protocol, true));
    }
    let text = result?;
    if !text.is_empty() {
        tokio::select! {
            biased;
            () = git::stopped(stop) => return Err(failure(E::Cancelled, true)),
            sent = timeout(Duration::from_secs(2), events.send(WorkerEvent::Text(text))) => {
                sent.map_err(|_| failure(E::Timeout, true))?
                    .map_err(|_| failure(E::Cancelled, true))?;
            }
        }
    }
    Ok(())
}

fn group_gone(pid: u32) -> bool {
    // SAFETY: signal zero only checks the process group's continued existence.
    pid > 1
        && unsafe { libc::kill(-(pid as i32), 0) } < 0
        && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}
