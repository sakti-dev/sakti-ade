//! Credential-free catalog, explicit managed installation, and the shared no-tools execution port.
mod acp;
mod archive;
pub(crate) mod catalog_view;
mod disk;
mod http;
mod installation;
mod launch;
mod preflight;
mod process;
mod providers;
mod registry;
mod session;

pub(crate) use http::router;
use sakti_protocol::AgentCatalog;
use sakti_runtime_contract::{DispatchState, RunErrorCode as E, RunPort};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::sync::watch;

#[derive(Clone)]
pub(crate) struct Harnesses(Arc<Inner>);
struct Inner {
    root: PathBuf,
    mutation: tokio::sync::Mutex<()>,
    stop: watch::Sender<bool>,
    jobs: Mutex<usize>,
    changed: watch::Sender<usize>,
}
pub(crate) fn open(data_dir: &Path) -> Result<Harnesses, String> {
    if !data_dir.is_absolute() {
        return Err("invalid_configuration".into());
    }
    let root = data_dir.canonicalize().map_err(|_| "store_unavailable")?;
    disk::directory(&root.join("harnesses")).map_err(|_| "store_unavailable")?;
    // A pinned immutable registry also works offline. Do not fetch "latest" here.
    let snap = root.join("harnesses/registry.json");
    if !std::fs::metadata(&snap).is_ok_and(|m| m.len() == registry::BASELINE.len() as u64)
        || std::fs::read_to_string(&snap).ok().as_deref() != Some(registry::BASELINE)
    {
        disk::write(&snap, registry::BASELINE.as_bytes()).map_err(|_| "store_unavailable")?;
    }
    installation::recover(&root)?;
    Ok(Harnesses(Arc::new(Inner {
        root,
        mutation: tokio::sync::Mutex::new(()),
        stop: watch::channel(false).0,
        jobs: Mutex::new(0),
        changed: watch::channel(0).0,
    })))
}
struct Lease(Arc<Inner>);
impl Drop for Lease {
    fn drop(&mut self) {
        if let Ok(mut n) = self.0.jobs.lock() {
            *n -= 1;
            self.0.changed.send_replace(*n);
        }
    }
}
impl Harnesses {
    fn lease(&self) -> Result<Lease, E> {
        let mut n = self.0.jobs.lock().map_err(|_| E::Unavailable)?;
        if *self.0.stop.borrow() {
            return Err(E::Cancelled);
        }
        if *n >= 64 {
            return Err(E::Unavailable);
        }
        *n += 1;
        self.0.changed.send_replace(*n);
        Ok(Lease(self.0.clone()))
    }
    fn workspace(&self) -> Result<PathBuf, String> {
        let p = self.0.root.join("harnesses/probe-cwd");
        disk::directory(&p).map_err(|_| "store_unavailable")?;
        Ok(p)
    }
    pub(crate) async fn catalog(&self) -> Result<AgentCatalog, String> {
        Ok(catalog_view::catalog(&self.0.root))
    }
    pub(crate) fn run_port(&self) -> RunPort {
        let h = self.clone();
        Arc::new(move |req, tx, stop| {
            let h = h.clone();
            Box::pin(async move {
                let pre = |e| session::fail(e, false);
                let lease = h.lease().map_err(pre)?;
                let job = tokio::spawn(async move {
                    let _lease = lease;
                    let rec = registry::get(&req.selection.configuration.agent_id)
                        .ok_or_else(|| pre(E::Unavailable))?;
                    let prompt = session::text_input(&req, &h.0.root).map_err(pre)?;
                    let input = session::Input {
                        config: &req.selection.configuration,
                        prompt,
                        tx: &tx,
                    };
                    let mut last = pre(E::Unavailable);
                    for path in launch::candidates(&h.0.root, rec).into_iter().take(5) {
                        match session::exchange(
                            &h.0.root,
                            &req.cwd,
                            rec,
                            &path,
                            Some(&input),
                            stop.clone(),
                            h.0.stop.subscribe(),
                        )
                        .await
                        {
                            Ok(v) => {
                                return v
                                    .completion
                                    .ok_or_else(|| session::fail(E::Protocol, true));
                            }
                            Err(e)
                                if e.dispatch == DispatchState::NotDispatched
                                    && matches!(
                                        e.code,
                                        E::Protocol
                                            | E::Timeout
                                            | E::Unavailable
                                            | E::PolicyUnsupported
                                    ) =>
                            {
                                if last.code != E::PolicyUnsupported
                                    || e.code == E::PolicyUnsupported
                                {
                                    last = e;
                                }
                            }
                            Err(e) => return Err(e),
                        }
                    }
                    Err(last)
                });
                // If the job panicked, dispatch cannot be disproved.
                job.await
                    .unwrap_or_else(|_| Err(session::fail(E::Protocol, true)))
            })
        })
    }
    pub(crate) fn stop(&self) {
        self.0.stop.send_replace(true);
    }

    pub(crate) async fn shutdown(&self) -> Result<(), String> {
        let mut counts = self.0.changed.subscribe();
        {
            let _lock = self.0.jobs.lock().map_err(|_| "store_unavailable")?;
            self.stop();
        }
        while *counts.borrow_and_update() != 0 {
            counts.changed().await.map_err(|_| "store_unavailable")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod testing;
