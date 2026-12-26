//! Runs an isolated loopback Iroh relay for cross-process transport checks.
//!
//! By default it serves plain HTTP on `127.0.0.1:0`. Pass `--tls` to serve
//! HTTPS with a generated test CA and leaf certificate. `--bind ADDR` selects
//! the listener address, `--san NAME` adds a certificate SAN, and
//! `--trust-root-out PATH` writes the DER encoded test CA certificate so
//! clients can retain ordinary certificate verification through a test trust
//! root.
//!
//! Prints one JSON line on stdout when ready:
//! `{"event":"relay_started","relay_url":"https://127.0.0.1:<port>/"}`.
//! It exits cleanly on SIGINT or SIGTERM.

use std::{fs, io::Write, net::SocketAddr};

use anyhow::{Context, Result, bail};
use tokio::signal::unix::{SignalKind, signal};

#[path = "../src/peer_policy/relay_fixture.rs"]
mod relay_fixture;

#[tokio::main]
async fn main() -> Result<()> {
    let mut tls = false;
    let mut bind: Option<SocketAddr> = None;
    let mut trust_root_out = None;
    let mut san_names = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--tls" => tls = true,
            "--bind" => {
                let value = args
                    .next()
                    .context("expected socket address after --bind")?;
                bind = Some(value.parse().context("invalid --bind socket address")?);
            }
            "--san" => {
                san_names.push(args.next().context("expected name after --san")?);
            }
            "--trust-root-out" => {
                trust_root_out = Some(
                    args.next()
                        .context("expected path after --trust-root-out")?,
                );
            }
            other => bail!("unknown argument {other:?}"),
        }
    }
    let relay = if tls {
        let bind = bind.unwrap_or_else(|| "127.0.0.1:0".parse().expect("valid default bind"));
        relay_fixture::TestRelay::start_tls_on(bind, &san_names).await?
    } else {
        match bind {
            Some(bind) => relay_fixture::TestRelay::start_http(bind).await?,
            None => relay_fixture::TestRelay::start().await?,
        }
    };
    let mut startup = serde_json::json!({
        "event": "relay_started",
        "relay_url": relay.url().to_string(),
    });
    if let Some(path) = trust_root_out.as_ref() {
        let trust_root = relay
            .trust_root_der()
            .context("--trust-root-out requires --tls")?;
        fs::write(path, trust_root).with_context(|| format!("write relay trust root {path:?}"))?;
        startup["trust_root"] = serde_json::json!(path);
    }
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout, "{}", startup)?;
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
