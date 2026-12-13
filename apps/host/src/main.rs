mod agents;
mod builds;
mod config;
mod harnesses;
mod http;
mod lifecycle_contract;
mod mission_diffs;
mod mission_lifecycle;
mod mission_merge;
mod mission_verify;
mod missions;
mod plan;
mod projects;
mod services;

use harnesses::catalog_view;
mod specify;
mod work_slices;
mod worker_attempt_details;
mod worker_chat;
mod worker_credentials;
mod worker_execution;
mod worker_integration;
mod worker_recovery;
#[allow(
    dead_code,
    reason = "Shared across independently applied Worker patches"
)]
mod worker_runtime_contract;

use std::{future::Future, io, process::ExitCode};

use tokio::net::TcpListener;
use tracing_subscriber::{EnvFilter, filter::LevelFilter};

fn worker_pi_extension() -> &'static str {
    worker_execution::restricted::pi::extension_source()
}

#[tokio::main]
async fn main() -> ExitCode {
    let filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .from_env_lossy();
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(filter)
        .with_writer(io::stderr)
        .init();

    if let Err(error) = run().await {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}

async fn run() -> Result<(), String> {
    let address = config::listen_addr()?;
    let listener = TcpListener::bind(address)
        .await
        .map_err(|error| format!("Could not bind Host to {address}: {error}"))?;
    let bound_address = listener
        .local_addr()
        .map_err(|error| format!("Could not read Host listener address: {error}"))?;
    let shutdown = shutdown_signal()
        .map_err(|error| format!("Could not install Host shutdown handlers: {error}"))?;

    let data_dir = config::data_dir()?;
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
    let stop = host.stop.clone();
    let router = http::router(host.plan.clone())
        .merge(harnesses::router(host.harnesses.clone()))
        .merge(agents::router(services.agents.clone()))
        .merge(missions::router(services.missions.clone()))
        .merge(specify::router(services.specify.clone()))
        .merge(builds::router((*services.builds).clone()))
        .merge(work_slices::router(services.slices.clone()))
        .merge(worker_credentials::router(data_dir.clone(), bound_address))
        .merge(worker_attempt_details::router(data_dir.clone()))
        .merge(worker_chat::router(data_dir.clone()))
        .merge(worker_recovery::router(data_dir.clone()))
        .merge(mission_diffs::router(data_dir))
        .merge(mission_lifecycle::router(services.lifecycle.clone()))
        .merge(worker_execution::router(services.workers.clone()))
        .merge(services.worker_capabilities.clone())
        .merge(worker_integration::router(services.integration.clone()))
        .merge(mission_verify::router(services.verify.clone()))
        .merge(mission_merge::router(services.merge.clone()));
    tracing::info!(event = "host_started", address = %bound_address, "Host listening");
    let runtime = host.harnesses.clone();
    let served = axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            shutdown.await;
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
    served.map_err(|error| format!("Could not serve Host HTTP: {error}"))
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
