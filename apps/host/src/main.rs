mod agents;
mod config;
mod db;
mod harnesses;
mod http;
mod logging;
mod missions;
#[path = "projects/onboarding/mod.rs"]
mod onboarding;
mod plan;
mod projects;
mod services;
mod skills;
mod workers;
mod ws;

use std::{future::Future, io, path::PathBuf, process::ExitCode};

use tokio::net::TcpListener;

use harnesses::catalog;
// Standalone service tests mount selected modules at crate root. Share those
// dependency names without compiling a second copy in the Host.
pub(crate) use harnesses::credentials as worker_credentials;
pub(crate) use missions::{
    build as builds, contract as lifecycle_contract, integration as worker_integration,
    verify as mission_verify, work_slices,
};
pub(crate) use workers::{contract as worker_runtime_contract, execution as worker_execution};

#[tokio::main]
async fn main() -> ExitCode {
    // Never acquire the HTTP listener or the Host store lock for a Worker tool.
    if let Some(status) = harnesses::toolkits::mcp::entry().await {
        return status;
    }
    if let Some(status) = harnesses::codedb::entry().await {
        return status;
    }
    let storage = config::storage_paths().and_then(|paths| {
        let log = paths
            .log
            .as_deref()
            .map(logging::open_log)
            .transpose()
            .map_err(|error| format!("Could not open the production Host log: {error}"))?;
        Ok((paths.data, log))
    });

    let result = match storage {
        Ok((data, log)) => {
            logging::init(log);
            run(data).await
        }
        Err(error) => {
            logging::init(None);
            Err(error)
        }
    };
    if let Err(error) = result {
        tracing::error!(event = "host_failed", %error, "Host exited with an error");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}

async fn run(data_dir: PathBuf) -> Result<(), String> {
    let address = config::listen_addr()?;
    let listener = TcpListener::bind(address)
        .await
        .map_err(|error| format!("Could not bind Host to {address}: {error}"))?;
    let bound_address = listener
        .local_addr()
        .map_err(|error| format!("Could not read Host listener address: {error}"))?;
    let shutdown = shutdown_signal()
        .map_err(|error| format!("Could not install Host shutdown handlers: {error}"))?;

    let host = plan::PlanHost::start(data_dir.clone()).await?;
    let data_dir = match data_dir.canonicalize() {
        Ok(root) => root,
        Err(_) => {
            host.shutdown().await?;
            return Err("Invalid Host data root".into());
        }
    };
    let services = match services::Services::start(
        data_dir.clone(),
        host.plan.clone(),
        host.harnesses.clone(),
        host.stop.subscribe(),
    )
    .await
    {
        Ok(services) => services,
        Err(error) => {
            host.stop.send_replace(true);
            host.shutdown().await?;
            return Err(error);
        }
    };
    let ws_hub = match ws::WsHub::with_history(&data_dir.join("host.sqlite3")) {
        Ok(hub) => hub,
        Err(error) => {
            host.stop.send_replace(true);
            services.shutdown().await?;
            host.shutdown().await?;
            return Err(format!("Could not open chat stream history: {error}"));
        }
    };
    let publish_hub = ws_hub.clone();
    host.harnesses
        .set_ws_publisher(std::sync::Arc::new(move |scope, id, turn_id, event| {
            publish_hub.publish(scope, id, turn_id, event);
        }));
    let stop = host.stop.clone();
    use harnesses::toolkits::{codemode::assessment, subagents};
    use onboarding::recovery::{RoleRecovery, callbacks};
    let (captain_list, captain_resume) = callbacks(
        &host.plan,
        |role| async move { role.list_workspace_recovery().await },
        |role, id, target| async move { role.resume_workspace_recovery(id, target).await },
    );
    let (leader_list, leader_resume) = callbacks(
        &services.specify,
        |role| async move { role.list_workspace_recovery().await },
        |role, id, target| async move { role.resume_workspace_recovery(id, target).await },
    );
    let (worker_list, worker_resume) = callbacks(
        &services.workers,
        |role| async move { role.list_workspace_recovery().await },
        |role, id, target| async move { role.resume_workspace_recovery(id, target).await },
    );
    let (verify_list, verify_resume) = callbacks(
        &services.verify,
        |role| async move { role.list_workspace_recovery().await },
        |role, id, target| async move { role.resume_workspace_recovery(id, target).await },
    );
    let (subagent_list, subagent_resume) = callbacks(
        &host.harnesses,
        |role| async move { subagents::list_workspace_recovery(&role).await },
        |role, id, target| async move { subagents::resume_workspace_recovery(&role, id, target).await },
    );
    let (assessment_list, assessment_resume) = callbacks(
        &host.harnesses,
        |role| async move { assessment::list_workspace_recovery(&role).await },
        |role, id, target| async move { assessment::resume_workspace_recovery(&role, id, target).await },
    );
    let recovery = RoleRecovery {
        captain_list,
        captain_resume,
        leader_list,
        leader_resume,
        worker_list,
        worker_resume,
        verify_list,
        verify_resume,
        subagent_list,
        subagent_resume,
        assessment_list,
        assessment_resume,
    };
    let onboarding = onboarding::router_with_recovery(
        data_dir.clone(),
        services.agents.clone(),
        host.harnesses.clone(),
        stop.subscribe(),
        recovery,
    );
    let router = http::router(host.plan.clone())
        .merge(ws::router(ws_hub))
        .merge(harnesses::toolkits::codemode::approvals::router(
            data_dir.clone(),
        ))
        .merge(onboarding)
        .merge(harnesses::router(host.harnesses.clone()))
        .merge(harnesses::toolkits::scripts::router(
            host.harnesses.scripts(),
        ))
        .merge(agents::router(services.agents.clone()))
        .merge(skills::router(data_dir.clone()))
        .merge(missions::approval::router(services.missions.clone()))
        .merge(missions::specify::router(services.specify.clone()))
        .merge(missions::build::router((*services.builds).clone()))
        .merge(missions::work_slices::router(services.slices.clone()))
        .merge(worker_credentials::router(data_dir.clone(), bound_address))
        .merge(workers::attempt_details::router(data_dir.clone()))
        .merge(db::conversation_context::http::router(data_dir.clone()))
        .merge(workers::chat::router(data_dir.clone()))
        .merge(workers::recovery::router(data_dir.clone()))
        .merge(missions::diffs::router(data_dir))
        .merge(missions::lifecycle::router(services.lifecycle.clone()))
        .merge(worker_execution::router(services.workers.clone()))
        .merge(services.worker_capabilities.clone())
        .route(
            "/v1/worker-runtime-capabilities/pi/models",
            axum::routing::get(services::pi_worker_models),
        )
        .merge(missions::integration::router(services.integration.clone()))
        .merge(missions::verify::router(services.verify.clone()))
        .merge(missions::merge::router(services.merge.clone()))
        .layer(axum::middleware::from_fn(logging::http));
    tracing::info!(event = "host_started", address = %bound_address, "Host listening");
    let runtime = host.harnesses.clone();
    let served = axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            shutdown.await;
            tracing::info!(event = "host_shutdown_requested");
            stop.send_replace(true);
            runtime.stop();
        })
        .await;
    host.stop.send_replace(true);
    // Reap every service before releasing PlanHost's exclusive data-directory lock.
    let services_stopped = services.shutdown().await;
    let plan_stopped = host.shutdown().await;
    services_stopped?;
    plan_stopped?;
    served.map_err(|error| format!("Could not serve Host HTTP: {error}"))?;
    tracing::info!(event = "host_stopped");
    Ok(())
}

#[cfg(unix)]
fn shutdown_signal() -> io::Result<impl Future<Output = ()>> {
    use tokio::signal::unix::{SignalKind, signal};

    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;

    Ok(async move {
        tokio::select! {
            _ = interrupt.recv() => {}
            _ = terminate.recv() => {}
        }
    })
}

#[cfg(not(unix))]
fn shutdown_signal() -> io::Result<impl Future<Output = ()>> {
    Ok(async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::error!(event = "shutdown_signal_failed", %error, "Could not wait for Ctrl+C");
        }
    })
}
