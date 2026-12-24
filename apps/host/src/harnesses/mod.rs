//! Credential-free catalog, explicit managed installation, and the shared no-tools execution port.
mod acp;
pub(crate) mod catalog;
#[path = "../toolkits/codedb/mod.rs"]
#[cfg_attr(
    test,
    allow(dead_code, reason = "Test crates mount subsets of the Host")
)]
pub(crate) mod codedb;
pub(crate) mod credentials;
mod disk;
mod http;
mod installation;
mod launch;
mod preflight;
pub(crate) mod process;
pub(crate) mod providers;
mod registry;
mod retry;
pub(crate) mod roles;
mod turn;
use acp::session;
#[cfg(test)]
use installation::archive;
#[path = "providers/vibe/worker/codedb.rs"]
pub(crate) mod codedb_vibe;
#[path = "../toolkits/mod.rs"]
pub(crate) mod toolkits;
#[path = "providers/vibe/worker/command.rs"]
pub(crate) mod vibe_codedb_command;
#[cfg(test)]
#[allow(
    dead_code,
    reason = "The deferred Antigravity adapter is exercised in its standalone suite"
)]
pub(crate) mod worker_rpc;

pub(crate) use http::router;
#[allow(
    unused_imports,
    reason = "Standalone harness tests omit Pi Worker production wiring"
)]
pub(crate) use process::{Tree as ProcessTree, worker_scope_proven_empty};
pub(crate) use providers::codex::codex_worker_checkpoint;
#[cfg_attr(test, allow(unused_imports))]
pub(crate) use providers::pi::config as pi_configured;
pub(crate) use providers::pi::session::pi_worker_checkpoint;
#[allow(
    unused_imports,
    reason = "Entry point for opt-in Code Mode role launch"
)]
pub(crate) use providers::pi::session::{admit_codemode_event, codemode_launch_args};
use sakti_protocol::AgentCatalog;
use sakti_runtime_contract::{DispatchState, RunErrorCode as E, RunPort, RunPurpose};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};
use tokio::sync::watch;

pub(crate) fn recover_owned_scopes(root: &Path) -> std::io::Result<()> {
    process::recover_owned_scopes(root)?;
    providers::codex::clean_login_homes(root)
}

#[derive(Clone)]
pub(crate) struct Harnesses(Arc<Inner>);
struct Inner {
    root: PathBuf,
    scripts: Arc<toolkits::scripts::Scripts>,
    indexes: Arc<toolkits::codedb_turns::Indexes>,
    assessment_owners: OnceLock<toolkits::codemode::assessment::Owners>,
    ws: OnceLock<toolkits::codemode::supervisor::WsPublish>,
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
        scripts: toolkits::scripts::Scripts::open(root.clone()),
        indexes: Arc::default(),
        assessment_owners: OnceLock::new(),
        ws: OnceLock::new(),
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
    pub(crate) fn warm_indexes(&self, projects: &[toolkits::workspace::paths::ProjectMount]) {
        if *self.0.stop.borrow() || projects.is_empty() {
            return;
        }
        if let Ok(index) = self.0.indexes.bind(&self.0.root, projects) {
            tokio::spawn(async move {
                if let Err((project_id, reason)) = index.prepare().await {
                    tracing::debug!(event = "codedb_warmup_failed", project_id, reason);
                }
            });
        }
    }

    pub(crate) fn root(&self) -> PathBuf {
        self.0.root.clone()
    }

    pub(crate) fn scripts(&self) -> Arc<toolkits::scripts::Scripts> {
        self.0.scripts.clone()
    }

    pub(crate) fn set_ws_publisher(&self, publish: toolkits::codemode::supervisor::WsPublish) {
        let _ = self.0.ws.set(publish);
    }

    pub(crate) fn ws_publish(
        &self,
        scope: sakti_protocol::ConversationScope,
        id: &str,
        turn_id: &str,
        event: sakti_protocol::CodemodeWsEvent,
    ) {
        if let Some(publish) = self.0.ws.get() {
            publish(scope, id, turn_id, event);
        }
    }

    fn lease(&self) -> Result<Lease, E> {
        let mut n = self.0.jobs.lock().map_err(|_| E::Unavailable)?;
        if *self.0.stop.borrow() {
            return Err(E::Cancelled);
        }
        if *n >= 64 {
            return Err(E::StartupBusy);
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
        Ok(catalog::catalog(&self.0.root))
    }
    pub(crate) fn run_port(&self) -> RunPort {
        self.scoped_port(None)
    }

    fn scoped_port(&self, tools: Option<Arc<toolkits::Grant>>) -> RunPort {
        let h = self.clone();
        Arc::new(move |req, tx, stop| {
            let h = h.clone();
            let tools = tools.clone();
            Box::pin(async move {
                let pre = |e| turn::fail(e, false);
                if tools.as_ref().is_some_and(|t| !t.claim(&req)) {
                    return Err(pre(E::PolicyUnsupported));
                }
                if let Some(grant) = &tools {
                    grant.bind_stop(stop.clone());
                }
                let stream = tools
                    .as_ref()
                    .and_then(|grant| grant.chat_stream())
                    .map(|(scope, id, turn)| (h.clone(), scope, id, turn));
                let job = tokio::spawn(turn::CHAT_STREAM.scope(stream, async move {
                    let mut retry = retry::LaunchRetry::new(
                        h.0.root.join("host.sqlite3"),
                        tools.as_ref().and_then(|grant| grant.chat_stream()),
                        &req.attempt_id,
                    );
                    let result = async {
                        let _lease = loop {
                            match h.lease() {
                                Err(E::StartupBusy)
                                    if tools.as_ref().is_some_and(|grant| grant.is_codemode()) =>
                                {
                                    retry
                                        .wait(stop.clone(), h.0.stop.subscribe())
                                        .await
                                        .map_err(pre)?;
                                }
                                result => break result.map_err(pre)?,
                            }
                        };
                        let rec = registry::get(&req.selection.configuration.agent_id)
                            .ok_or_else(|| pre(E::Unavailable))?;
                        let database = h.0.root.join("host.sqlite3");
                        let enabled = match tokio::fs::metadata(&database).await {
                            // Standalone harnesses have no Host database.
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
                            Err(_) => return Err(pre(E::Unavailable)),
                            Ok(_) => {
                                let mut db = crate::db::connect_sqlite(
                                    &database,
                                    crate::db::Policy::Observation,
                                )
                                .await
                                .map_err(|_| pre(E::Unavailable))?;
                                crate::agents::plan_runtime_enabled(&mut db, rec.key())
                                    .await
                                    .map_err(|_| pre(E::Unavailable))?
                            }
                        };
                        if !enabled {
                            return Err(pre(E::Unavailable));
                        }
                        if tools.as_ref().is_some_and(|g| g.is_codemode()) {
                            roles::codemode_ready(rec.key()).map_err(pre)?;
                        }
                        if let Some(grant) = &tools {
                            if grant.review_session().is_some() && !grant.active().await {
                                return Err(pre(E::PolicyUnsupported));
                            }
                            grant
                                .prepare_index(&h.0.indexes, stop.clone(), h.0.stop.subscribe())
                                .await
                                .map_err(pre)?;
                        }
                        let req = if let Some(grant) = &tools {
                            grant
                                .prepare_notifications(req)
                                .await
                                .map_err(|_| pre(E::Protocol))?
                        } else {
                            req
                        };
                        let prompt =
                            if let Some(g) = tools.as_ref().filter(|g| g.is_pi_onboarding()) {
                                let resumed = g
                                    .native_plan()
                                    .is_some_and(|(_, plan)| plan.previous.is_some());
                                turn::pi_onboarding_input(&req, &h.0.root, resumed)
                            } else {
                                turn::text_input(&req, &h.0.root)
                            }
                            .map_err(pre)?;
                        let role = roles::Route::admit(&req, rec, tools.as_deref()).map_err(pre)?;
                        let purpose = match req.purpose {
                            RunPurpose::Proposal | RunPurpose::Specify
                                if tools
                                    .as_ref()
                                    .is_some_and(|g| g.review_session() == Some("assessment")) =>
                            {
                                Some("assessment")
                            }
                            RunPurpose::Plan if tools.is_none() => None,
                            RunPurpose::Plan => Some("captain"),
                            RunPurpose::Specify => Some("leader"),
                            RunPurpose::Worker => Some("worker"),
                            RunPurpose::Verify => Some("verify"),
                            RunPurpose::Onboarding => Some("onboarding"),
                            RunPurpose::Subagent => Some("subagent"),
                            RunPurpose::Proposal | RunPurpose::SpecificationDraft => None,
                        };
                        let input = turn::Input {
                            capture: purpose.map(|purpose| (req.attempt_id.as_str(), purpose)),
                            config: &req.selection.configuration,
                            role,
                            prompt,
                            tx: &tx,
                        };
                        let mut last = pre(E::Unavailable);
                        for path in roles::candidates(&h.0.root, rec, role)
                            .map_err(pre)?
                            .into_iter()
                            .take(5)
                        {
                            let outcome =
                                if let Some(g) = tools.as_ref().filter(|g| g.is_codemode()) {
                                    // Never downgrade to a native or legacy tool catalog, including on retry.
                                    let ready = loop {
                                        retry.check_claim().map_err(pre)?;
                                        let outcome = retry::DISPATCH_DEADLINE_MS
                                            .scope(retry.deadline(), async {
                                                match rec.key() {
                                                    "pi" => {
                                                        providers::pi::session::exchange_codemode(
                                                            &h.0.root,
                                                            &req.cwd,
                                                            rec,
                                                            &path,
                                                            &input,
                                                            (stop.clone(), h.0.stop.subscribe()),
                                                            g,
                                                        )
                                                        .await
                                                    }
                                                    "codex" => {
                                                        providers::codex::exchange_codemode(
                                                            &h.0.root,
                                                            &req.cwd,
                                                            rec,
                                                            &path,
                                                            &input,
                                                            (stop.clone(), h.0.stop.subscribe()),
                                                            g,
                                                        )
                                                        .await
                                                    }
                                                    "mistral-vibe" => {
                                                        session::exchange_codemode(
                                                            &h.0.root,
                                                            &req.cwd,
                                                            rec,
                                                            &path,
                                                            &input,
                                                            stop.clone(),
                                                            h.0.stop.subscribe(),
                                                            g,
                                                        )
                                                        .await
                                                    }
                                                    _ => return Err(pre(E::PolicyUnsupported)),
                                                }
                                            })
                                            .await;
                                        match outcome {
                                            Err(failure)
                                                if failure.code == E::StartupBusy
                                                    && failure.dispatch
                                                        == DispatchState::NotDispatched =>
                                            {
                                                retry
                                                    .wait(stop.clone(), h.0.stop.subscribe())
                                                    .await
                                                    .map_err(pre)?;
                                                g.confirm_index().await.map_err(pre)?;
                                                if !g.active().await {
                                                    return Err(pre(E::Cancelled));
                                                }
                                            }
                                            result => break result?,
                                        }
                                    };
                                    return ready
                                        .completion
                                        .ok_or_else(|| turn::fail(E::Protocol, true));
                                } else if rec.key() == "codex" {
                                    providers::codex::exchange(
                                        &h.0.root,
                                        &req.cwd,
                                        rec,
                                        &path,
                                        Some(&input),
                                        (stop.clone(), h.0.stop.subscribe()),
                                        tools.as_ref(),
                                    )
                                    .await
                                } else if rec.key() == "pi" {
                                    providers::pi::session::exchange(
                                        &h.0.root,
                                        &req.cwd,
                                        rec,
                                        &path,
                                        Some(&input),
                                        (stop.clone(), h.0.stop.subscribe()),
                                        tools.as_ref(),
                                    )
                                    .await
                                } else {
                                    session::exchange_inner(
                                        &h.0.root,
                                        &req.cwd,
                                        rec,
                                        &path,
                                        Some(&input),
                                        stop.clone(),
                                        h.0.stop.subscribe(),
                                        None,
                                        tools.as_ref(),
                                        None,
                                    )
                                    .await
                                };
                            match outcome {
                                Ok(v) => {
                                    return v
                                        .completion
                                        .ok_or_else(|| turn::fail(E::Protocol, true));
                                }
                                Err(e)
                                    if e.dispatch == DispatchState::NotDispatched
                                        && role.is_none()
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
                    }
                    .await;
                    let shutting_down = *h.0.stop.borrow();
                    retry.finish(result.is_ok(), shutting_down).await;
                    result
                }));
                // If the job panicked, dispatch cannot be disproved.
                job.await
                    .unwrap_or_else(|_| Err(turn::fail(E::Protocol, true)))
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
        self.0.scripts.shutdown().await?;
        self.0.indexes.clear();
        Ok(())
    }
}

#[cfg(test)]
#[allow(unused_imports, reason = "Used by harnesses_service Codex role tests")]
pub(crate) use providers::codex::tests as codex_role_tests;
#[cfg(test)]
mod testing;

// A distinct managed entry point; the read-only RunPort above cannot opt into it.
#[allow(unused_imports, reason = "Managed Vibe restore is not yet enabled")]
pub(crate) use providers::vibe::worker_load;
pub(crate) use providers::vibe::worker_session::{
    results as vibe_worker_results, vibe_worker_checkpoint,
};
#[allow(
    unused_imports,
    reason = "Used by the Worker module after lifecycle assembly"
)]
pub(crate) use session::WorkerSignal;

#[allow(
    dead_code,
    reason = "Standalone read-only harness tests omit the Worker module"
)]
impl Harnesses {
    #[allow(
        clippy::too_many_arguments,
        reason = "The dispatch operation, not a provider PID, owns cleanup proof"
    )]
    pub(crate) async fn worker_turn(
        &self,
        root: &Path,
        cwd: &Path,
        config: &sakti_protocol::AgentConfiguration,
        prompt: String,
        signals: tokio::sync::mpsc::Sender<WorkerSignal>,
        stop: watch::Receiver<bool>,
        operation_id: &str,
    ) -> Result<(), sakti_runtime_contract::RunFailure> {
        let pre = |e| turn::fail(e, false);
        if root != self.0.root || config.agent_id != "mistral-vibe" {
            return Err(pre(E::PolicyUnsupported));
        }
        let _lease = self.lease().map_err(pre)?;
        let rec = registry::get(&config.agent_id).ok_or_else(|| pre(E::Unavailable))?;
        let base = root.join("harnesses").join(rec.key());
        let active = disk::read::<installation::Active>(&base.join("active.json"), 16384)
            .map_err(|_| pre(E::Unavailable))?;
        let exe = active
            .checked(&base, rec)
            .ok_or_else(|| pre(E::Unavailable))?;
        let (tx, _rx) = tokio::sync::mpsc::channel(1);
        let input = turn::Input {
            capture: Some((operation_id, "worker")),
            config,
            role: None,
            prompt: serde_json::json!([{"type":"text","text":prompt}]),
            tx: &tx,
        };
        session::exchange_inner(
            root,
            cwd,
            rec,
            &exe,
            Some(&input),
            stop,
            self.0.stop.subscribe(),
            Some((&signals, operation_id)),
            None,
            None,
        )
        .await
        .map(|_| ())
    }
}

#[cfg(test)]
mod index_gate_tests {
    use super::toolkits::codemode::{
        CodemodeRegistry,
        port::{CodemodePortConfig, codemode_port},
        roles::CodemodeRole,
        supervisor::{NoopEvents, Supervisor},
    };
    use super::toolkits::workspace::paths::{PathPolicy, ProjectMount};
    use super::*;
    use crate::db::activity::Scope;

    #[tokio::test]
    async fn invalid_source_fails_before_provider_dispatch() {
        let dir = tempfile::tempdir().expect("Host root");
        let root = dir.path().canonicalize().expect("canonical Host root");
        let host = super::open(&root).expect("fixture Host");
        let source = root.join("checkout");
        std::fs::create_dir(&source).expect("checkout directory without a Git view");
        std::fs::create_dir_all(root.join("tools/bin")).expect("tool directory");
        std::fs::write(root.join("tools/bin/codedb"), b"fixture").expect("enable test admission");
        let mut db = crate::db::connect_sqlite(
            &root.join("host.sqlite3"),
            crate::db::Policy::ServiceStartup,
        )
        .await
        .expect("fixture database");
        reylo::sqlx::raw_sql(
            "CREATE TABLE subagent_runs(id TEXT PRIMARY KEY, status TEXT);
             INSERT INTO subagent_runs VALUES ('run', 'running');",
        )
        .execute(&mut db)
        .await
        .expect("active subagent grant");
        drop(db);
        let cwd = root.join("subagent-run");
        std::fs::create_dir(&cwd).expect("provider scratch");
        let selection = sakti_protocol::AgentSelection {
            profile_id: None,
            configuration: sakti_protocol::AgentConfiguration {
                agent_id: "pi".into(),
                model: None,
                options: Default::default(),
            },
        };
        let config = CodemodePortConfig {
            scope: Scope::Subagent,
            conversation_id: "run".into(),
            turn_id: "run".into(),
            policy: Arc::new(PathPolicy {
                role: CodemodeRole::SubagentExplore,
                host_data_dir: root.clone(),
                home_dir: None,
                projects: vec![ProjectMount {
                    project_id: "project".into(),
                    name: "Project".into(),
                    worktree_root: source,
                    pinned_commit: None,
                }],
                other_registered_project_roots: vec![],
                allowed_external_roots: Some(vec![]),
            }),
            registry: Arc::new(CodemodeRegistry::default()),
            domain: None,
            index: None,
            events: Arc::new(NoopEvents),
            supervisor: Supervisor::with_helper_bin(
                &root,
                &std::env::current_exe().expect("trusted fixture executable"),
            )
            .expect("helper placeholder never launches"),
        };
        let port = codemode_port(&host, "run", selection.clone(), config);
        let (_cancel, stop) = tokio::sync::watch::channel(false);
        let (tx, _rx) = tokio::sync::mpsc::channel(1);
        let error = port(
            sakti_runtime_contract::RunRequest {
                attempt_id: "run".into(),
                selection,
                data_dir: root,
                cwd,
                purpose: RunPurpose::Subagent,
                instructions: String::new(),
                history: vec![],
                prompt: "Inspect the project.".into(),
            },
            tx,
            stop,
        )
        .await
        .expect_err("an invalid source cannot admit a provider");
        assert_eq!(error.code, E::IndexUnavailable);
        assert_eq!(
            error.dispatch,
            sakti_runtime_contract::DispatchState::NotDispatched
        );
    }
}
