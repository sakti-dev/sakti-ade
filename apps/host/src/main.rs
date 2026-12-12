mod config;
mod http;
mod plan;
mod projects;

use std::{future::Future, io, process::ExitCode};

use tokio::net::TcpListener;
use tracing_subscriber::{EnvFilter, filter::LevelFilter};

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

    let host = plan::PlanHost::start(config::data_dir()?).await?;
    let stop = host.stop.clone();
    tracing::info!(event = "host_started", address = %bound_address, "Host listening");
    let served = axum::serve(listener, http::router(host.plan.clone()))
        .with_graceful_shutdown(async move {
            shutdown.await;
            stop.send_replace(true);
        })
        .await;
    host.shutdown().await?;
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
