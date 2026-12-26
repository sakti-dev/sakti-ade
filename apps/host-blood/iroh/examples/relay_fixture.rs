//! Runs an isolated loopback Iroh relay for cross-process transport checks.
//!
//! Prints one JSON line on stdout when ready:
//! `{"event":"relay_started","relay_url":"http://127.0.0.1:<port>/"}`.
//! It exits cleanly on SIGINT or SIGTERM.

use std::io::Write;

use anyhow::Result;
use tokio::signal::unix::{SignalKind, signal};

#[path = "../src/peer_policy/relay_fixture.rs"]
mod relay_fixture;

#[tokio::main]
async fn main() -> Result<()> {
    let relay = relay_fixture::TestRelay::start().await?;
    let mut stdout = std::io::stdout().lock();
    writeln!(
        stdout,
        "{}",
        serde_json::json!({
            "event": "relay_started",
            "relay_url": relay.url().to_string(),
        })
    )?;
    stdout.flush()?;
    drop(stdout);

    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    tokio::select! {
        _ = interrupt.recv() => {}
        _ = terminate.recv() => {}
    }
    relay.shutdown().await?;
    Ok(())
}
