//! Separate action-capable Pi boundary. The Plan/Specify/Verify no-tools
//! wrapper and the Host's before/after Git ledger checks remain unchanged.
mod codedb;
mod launch;
mod rpc;

use crate::harnesses::pi_configured as configured;
use crate::{
    builds::git,
    harnesses::{
        Harnesses, ProcessTree as Tree, toolkits::mcp::WorkerLink, worker_scope_proven_empty,
    },
    worker_execution::{
        WorkerEvent, WorkerPort, WorkerRun,
        native_resume::{Request, Response, Verified, evidence, matches_store},
        restricted,
    },
    worker_runtime_contract::{
        Enforcement, Mode, ModeCapability, PiRestriction, ProviderCapability, Resume,
    },
};
use launch::Launch;
use rpc::{Rpc, State};
use sakti_runtime_contract::{DispatchState, RunErrorCode as E, RunFailure};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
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

pub(crate) async fn configured_models() -> Result<
    (
        [(axum::http::HeaderName, &'static str); 1],
        axum::Json<Vec<sakti_protocol::AgentModel>>,
    ),
    axum::http::StatusCode,
> {
    spawn_blocking(configured::inventory)
        .await
        .map(|models| {
            (
                [(axum::http::header::CACHE_CONTROL, "no-store")],
                axum::Json(models),
            )
        })
        .map_err(|_| axum::http::StatusCode::SERVICE_UNAVAILABLE)
}

pub(crate) fn managed(harnesses: Harnesses) -> WorkerPort {
    Arc::new(move |run, events, stop| {
        Box::pin(run_managed(harnesses.clone(), run, events, stop, None))
    })
}

pub(crate) fn native_verified(harnesses: &Harnesses, run: &WorkerRun) -> Option<Verified> {
    launch::verified(harnesses, run, false)
}

pub(super) fn configured_native_verified(
    harnesses: &Harnesses,
    run: &WorkerRun,
) -> Option<Verified> {
    launch::verified(harnesses, run, true)
}

pub(crate) fn native_port(harnesses: Harnesses, store: PathBuf) -> WorkerPort {
    let full = harnesses.clone();
    let dir = store.clone();
    let unrestricted: WorkerPort = Arc::new(move |run, events, stop| {
        Box::pin(execute(
            full.clone(),
            run,
            events,
            stop,
            None,
            Some(dir.clone()),
        ))
    });
    // wrap creates a new operation-bound socket/hook and rejects prior answers.
    let bridge: restricted::RestrictedPiPort = Arc::new(move |run, events, stop, policy| {
        Box::pin(execute(
            harnesses.clone(),
            run,
            events,
            stop,
            Some(policy),
            Some(store.clone()),
        ))
    });
    restricted::wrap(unrestricted, bridge)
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
    store: Option<PathBuf>,
    restriction: Option<PiRestriction>,
    events: &'a mpsc::Sender<WorkerEvent>,
    stop: &'a watch::Receiver<bool>,
    lifecycle: Option<WorkerLink>,
}

impl Session<'_> {
    fn membership(&self, tree: &Tree) -> Result<(), E> {
        tree.verify()?;
        if let Some(dir) = self.store.as_deref()
            && (!matches_store(&self.run, dir)
                || !matches!(
                    worker_scope_proven_empty(&self.run.data_root, &self.run.operation_id),
                    Ok(Some(false))
                ))
        {
            return Err(E::PolicyUnsupported);
        }
        Ok(())
    }

    async fn request(&self, tree: &Tree, rpc: &mut Rpc, call: Request) -> Result<Response, E> {
        self.membership(tree)?;
        let response = rpc.negotiate(self.events, &self.run, call).await?;
        self.membership(tree)?;
        Ok(response)
    }

    fn confirm(&self, dir: &Path, id: &str) -> Result<Option<String>, E> {
        if !evidence::session(&self.run, dir, id) {
            return Err(E::PolicyUnsupported);
        }
        self.restriction
            .as_ref()
            .map(|_| launch::switched(&self.run, dir, id))
            .transpose()
    }

    async fn native(
        &self,
        tree: &Tree,
        rpc: &mut Rpc,
        pid: u32,
        dir: &Path,
    ) -> Result<(State, String), E> {
        let Response::Open { store, restore } = self.request(tree, rpc, Request::Open).await?
        else {
            return Err(E::Protocol);
        };
        if store.as_os_str() != dir.as_os_str()
            || (restore.is_none() && self.run.follow_up.is_some())
        {
            return Err(E::Protocol);
        }
        let bootstrap = rpc.configure(&self.run).await?;
        let policy = bootstrap.policy(&self.run)?;
        self.launch
            .verify(&self.run, self.restriction.as_ref(), pid)?;
        let replacing = restore
            .as_deref()
            .is_some_and(|id| evidence::missing(&self.run, dir, id));
        if replacing {
            let request = Request::Missing {
                id: restore.clone().ok_or(E::Protocol)?,
            };
            if !matches!(
                self.request(tree, rpc, request).await?,
                Response::Replacement
            ) {
                return Err(E::Protocol);
            }
        }
        let prior = restore.as_deref().filter(|_| !replacing);
        self.membership(tree)?;
        let state = rpc.switch(&self.run, dir, prior).await?;
        self.launch
            .verify(&self.run, self.restriction.as_ref(), pid)?;
        if state.policy(&self.run)? != policy
            || restore
                .as_deref()
                .is_some_and(|id| (id == state.session) == replacing)
        {
            return Err(E::PolicyUnsupported);
        }
        let ready = Request::Ready {
            id: state.session.clone(),
            policy: self.launch.bind_policy(policy),
            bridge_context: self.confirm(dir, &state.session)?,
        };
        let prompt = match self.request(tree, rpc, ready).await? {
            Response::Prompt { history }
                if history.is_some() == replacing
                    && restore.is_some() == self.run.follow_up.is_some() =>
            {
                self.run
                    .prompt_with_native(self.launch.prompt.clone(), history)?
            }
            Response::Recover { commit }
                if !replacing && restore.is_some() && self.run.follow_up.is_none() =>
            {
                self.run
                    .recovery_prompt(self.launch.prompt.clone(), &commit)?
            }
            _ => return Err(E::Protocol),
        };
        Ok((state, prompt))
    }

    async fn drive(&self, tree: &mut Tree, rpc: &mut Rpc) -> Result<String, E> {
        let pid = tree.child.id().ok_or(E::Protocol)?;
        if pid <= 1 || unsafe { libc::getpgid(pid as i32) } != pid as i32 {
            return Err(E::PolicyUnsupported);
        }
        let policy = self.restriction.as_ref();
        let (state, prompt) = timeout(Duration::from_secs(12), async {
            self.membership(tree)?;
            rpc.gate(self.events, Some(pid)).await?;
            self.membership(tree)?;
            let (state, prompt) = match self.store.as_deref() {
                Some(dir) => self.native(tree, rpc, pid, dir).await?,
                None => (rpc.configure(&self.run).await?, self.launch.prompt.clone()),
            };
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
            if let Some(dir) = self.store.as_deref() {
                self.confirm(dir, &state.session)?;
            }
            self.membership(tree)?;
            rpc.gate(self.events, None).await?;
            self.launch.verify(&self.run, policy, pid)?;
            if let Some(dir) = self.store.as_deref() {
                self.confirm(dir, &state.session)?;
            }
            self.membership(tree)?;
            if *self.stop.borrow() || self.stop.has_changed().is_err() {
                return Err(E::Cancelled);
            }
            Ok((state, prompt))
        })
        .await
        .map_err(|_| E::Timeout)??;
        // Both fresh and authorized restored operations get a fresh binding.
        // Never arm while native history, membership or dispatch is unproven.
        if let Some(link) = &self.lifecycle {
            link.arm(pid);
        }
        self.run.record_context(&prompt, Some(&state.model())).await;
        let outcome = rpc
            .turn(&self.launch, state, &prompt, self.events, &self.run.cwd)
            .await;
        if let Some(usage) = rpc.usage.take() {
            crate::db::conversation_context::usage(
                &self.run.data_root,
                &self.run.operation_id,
                usage,
            )
            .await;
        }
        let mut text = outcome?;
        if let Some(link) = &self.lifecycle
            && let Some(report) = link.finish().await
        {
            if text.len().saturating_add(report.len()) > 32768 {
                return Err(E::ReplyTooLarge);
            }
            text.push_str(&report);
            if !self.launch.public(&text) {
                return Err(E::Protocol);
            }
        }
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
        let mut rpc = Rpc::new(input, output, self.store.is_some());
        let result = tokio::select! {
            biased;
            () = git::stopped(self.stop.clone()) => Err(E::Cancelled),
            () = self.events.closed() => Err(E::Cancelled),
            result = timeout(Duration::from_secs(180), self.drive(tree, &mut rpc)) =>
                result.unwrap_or(Err(E::Timeout)),
        };
        if let Some(link) = &self.lifecycle {
            link.revoke();
        }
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
    execute(harnesses, run, events, stop, restriction, None).await
}

async fn execute(
    harnesses: Harnesses,
    run: WorkerRun,
    events: mpsc::Sender<WorkerEvent>,
    stop: watch::Receiver<bool>,
    restriction: Option<PiRestriction>,
    store: Option<PathBuf>,
) -> Result<(), RunFailure> {
    let pre = |code| failure(code, false);
    let dir = store.clone();
    let prepare = move || {
        let (launch, command) =
            Launch::prepare(&harnesses, &run, restriction.as_ref(), dir.as_deref())?;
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
    let mut launch = launch;
    let mut command = command;
    let lifecycle = if restriction.is_none() {
        WorkerLink::prepare(
            &mut command,
            &run.data_root,
            &run.cwd,
            &run.operation_id,
            &run.selection,
        )
        .await
    } else {
        None
    };
    if let Some(link) = &lifecycle {
        let mut note = String::from(
            "Optional Sakti tools: pipe an empty JSON object to sakti-lifecycle to list granted tools. To call a listed tool, send a JSON object with name and arguments. Reports do not approve delivery.\n",
        );
        note.push_str(&link.capabilities());
        note.push('\n');
        if let Some(skills) = link.skill_hint() {
            note.push_str(&skills);
            note.push_str("\n\n");
        }
        launch.prompt.insert_str(0, &note);
    } else {
        launch.prompt.insert_str(
            0,
            concat!("Capabilities for this turn\n", "Sakti tools: none.\n\n"),
        );
    }
    if launch.prompt.len() > 256 * 1024 {
        return Err(pre(E::UnsupportedConfiguration));
    }
    if *stop.borrow() || stop.has_changed().is_err() {
        return Err(pre(E::Cancelled));
    }
    let session = Session {
        lifecycle,
        harnesses,
        run,
        launch: Arc::new(launch),
        store,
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
    drop(session);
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

#[cfg(test)]
pub(super) fn controlled_proof(run: &WorkerRun, dir: &Path, id: &str) -> bool {
    launch::switched(run, dir, id).is_ok()
}

#[cfg(test)]
pub(super) async fn controlled_switch(
    run: &WorkerRun,
    dir: &Path,
    restore: Option<&str>,
    child: &mut tokio::process::Child,
) -> Result<[u8; 32], E> {
    let mut rpc = Rpc::new(
        child.stdin.take().unwrap(),
        child.stdout.take().unwrap(),
        true,
    );
    let bootstrap = rpc.configure(run).await?;
    let switched = rpc.switch(run, dir, restore).await?;
    rpc.close().await?;
    let policy = switched.policy(run)?;
    assert_eq!(policy, bootstrap.policy(run)?);
    Ok(policy)
}
