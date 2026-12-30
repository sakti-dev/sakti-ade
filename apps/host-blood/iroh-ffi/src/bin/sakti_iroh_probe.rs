//! Test-only Iroh client probe for end-to-end parity harnesses.
//!
//! The production `sakti-host-blood` binary and `libsakti_iroh_ffi.so` C ABI
//! stay strictly server-side. This helper speaks the same ALPNs and framing
//! over real QUIC or relay connections:
//!
//! - `sakti-iroh-probe --peer-id DIR`
//! - `sakti-iroh-probe --connect ENDPOINT_ID [SOCKET_ADDR]`
//! - `sakti-iroh-probe --subscribe ENDPOINT_ID [SOCKET_ADDR]`
//!
//! Optional environment variables:
//! - `SAKTI_BLOOD_IROH_CLIENT_DIR`: persistent client identity directory.
//! - `SAKTI_BLOOD_IROH_CLIENT_RELAY`: relay URL for relay-only client dials.
//! - `SAKTI_BLOOD_IROH_TRUST_ROOT`: DER trust root for HTTPS relay TLS.

use std::{
    fs,
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    os::unix::fs::PermissionsExt,
    path::Path,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use iroh::{
    Endpoint, EndpointAddr, EndpointId, RelayMode, RelayUrl,
    endpoint::{ConnectionError, VarInt, presets},
};
use sakti_iroh_ffi::{ALPN, SUBSCRIPTION_ALPN, probe_support};

const MAX_REQUEST: usize = 64 * 1024;
const MAX_RESPONSE: usize = 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(60);

fn load_or_create_dir_identity(dir: &Path) -> Result<iroh::SecretKey> {
    if !dir.exists() {
        fs::create_dir_all(dir)
            .with_context(|| format!("create identity directory {}", dir.display()))?;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
            .with_context(|| format!("set private permissions on {}", dir.display()))?;
    }
    probe_support::load_or_create_identity(dir)
}

fn read_stdin_bounded() -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    io::stdin()
        .take(MAX_REQUEST as u64 + 1)
        .read_to_end(&mut buf)
        .context("read request from stdin")?;
    ensure!(
        buf.len() <= MAX_REQUEST,
        "request exceeds {MAX_REQUEST} bytes"
    );
    Ok(buf)
}

fn parse_target(args: &[String]) -> Result<(EndpointId, Option<SocketAddr>)> {
    let Some(raw_id) = args.first() else {
        bail!("missing endpoint ID");
    };
    let endpoint_id = raw_id
        .parse::<EndpointId>()
        .with_context(|| format!("invalid endpoint ID {raw_id:?}"))?;
    let socket = match args.get(1) {
        Some(raw_addr) => Some(
            raw_addr
                .parse::<SocketAddr>()
                .with_context(|| format!("invalid socket address {raw_addr:?}"))?,
        ),
        None => None,
    };
    ensure!(args.len() <= 2, "unexpected extra argument {:?}", args[2]);
    Ok((endpoint_id, socket))
}

fn map_connection_error(err: ConnectionError) -> anyhow::Error {
    match err {
        ConnectionError::ApplicationClosed(close) if close.error_code == VarInt::from(1u32) => {
            anyhow::anyhow!("peer not admitted")
        }
        other => anyhow::anyhow!("Iroh connection closed: {other}"),
    }
}

async fn bind_client(relay: Option<&RelayUrl>, socket: Option<SocketAddr>) -> Result<Endpoint> {
    let mut builder = Endpoint::builder(presets::Minimal);
    if let Some(dir) = std::env::var_os("SAKTI_BLOOD_IROH_CLIENT_DIR") {
        if !dir.is_empty() {
            let key = load_or_create_dir_identity(Path::new(&dir))?;
            builder = builder.secret_key(key);
        }
    }
    if let Some(trust_path) = std::env::var_os("SAKTI_BLOOD_IROH_TRUST_ROOT") {
        if !trust_path.is_empty() {
            let ca = probe_support::trust_root_from_der_file(Path::new(&trust_path))?;
            builder = builder.ca_tls_config(ca);
        }
    }
    if let Some(relay_url) = relay {
        builder = builder
            .clear_relay_transports()
            .relay_mode(RelayMode::custom([relay_url.clone()]))
            .clear_ip_transports();
    } else {
        let bind_ip = match socket {
            Some(addr) if !addr.ip().is_loopback() => {
                if addr.is_ipv6() {
                    SocketAddr::new(std::net::Ipv6Addr::UNSPECIFIED.into(), 0)
                } else {
                    SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), 0)
                }
            }
            _ => SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)),
        };
        builder = builder
            .clear_relay_transports()
            .relay_mode(RelayMode::Disabled)
            .clear_ip_transports()
            .bind_addr(bind_ip)?;
    }
    let endpoint = builder.bind().await.context("bind Iroh client endpoint")?;
    if relay.is_some() {
        tokio::time::timeout(TIMEOUT, endpoint.online())
            .await
            .context("client relay registration timed out")?;
    }
    Ok(endpoint)
}

async fn run_client(subscribe: bool, args: &[String]) -> Result<()> {
    let (endpoint_id, socket) = parse_target(args)?;
    let relay = match std::env::var("SAKTI_BLOOD_IROH_CLIENT_RELAY") {
        Ok(raw) if !raw.trim().is_empty() => Some(
            raw.trim()
                .parse::<RelayUrl>()
                .with_context(|| format!("invalid client relay URL {raw:?}"))?,
        ),
        _ => None,
    };
    let mut addr = EndpointAddr::new(endpoint_id);
    if let Some(relay_url) = &relay {
        addr = addr.with_relay_url(relay_url.clone());
    }
    if let Some(direct) = socket {
        addr = addr.with_ip_addr(direct);
    }
    ensure!(
        socket.is_some() || relay.is_some(),
        "client target requires a socket address or SAKTI_BLOOD_IROH_CLIENT_RELAY"
    );

    let request = read_stdin_bounded()?;
    let endpoint = bind_client(relay.as_ref(), socket).await?;
    let alpn = if subscribe { SUBSCRIPTION_ALPN } else { ALPN };
    let connection = tokio::time::timeout(TIMEOUT, endpoint.connect(addr, alpn))
        .await
        .context("Iroh connect timed out")?
        .context("Iroh connect failed")?;

    let stream = tokio::time::timeout(TIMEOUT, connection.open_bi()).await;
    let (mut send, mut recv) = match stream {
        Ok(Ok(pair)) => pair,
        Ok(Err(err)) => {
            endpoint.close().await;
            return Err(map_connection_error(err));
        }
        Err(_) => {
            connection.close(VarInt::from(0u32), b"timeout");
            endpoint.close().await;
            bail!("opening Iroh stream timed out");
        }
    };

    if let Err(err) = send.write_all(&request).await {
        endpoint.close().await;
        if let Some(reason) = connection.close_reason() {
            return Err(map_connection_error(reason));
        }
        return Err(err).context("write Iroh request");
    }
    if let Err(err) = send.finish() {
        endpoint.close().await;
        if let Some(reason) = connection.close_reason() {
            return Err(map_connection_error(reason));
        }
        return Err(err).context("finish Iroh request stream");
    }

    let mut stdout = io::stdout().lock();
    let result = if subscribe {
        let mut saw_data = false;
        loop {
            match recv.read_chunk(64 * 1024).await {
                Ok(Some(chunk)) => {
                    saw_data = true;
                    stdout
                        .write_all(&chunk)
                        .context("write subscription chunk")?;
                    stdout.flush().context("flush subscription chunk")?;
                }
                Ok(None) => break Ok(()),
                Err(err) => {
                    if !saw_data {
                        if let Some(reason) = connection.close_reason() {
                            break Err(map_connection_error(reason));
                        }
                    }
                    break Err(err).context("read subscription stream");
                }
            }
        }
    } else {
        match recv.read_to_end(MAX_RESPONSE).await {
            Ok(reply) => {
                stdout.write_all(&reply).context("write Iroh reply")?;
                stdout.flush().context("flush Iroh reply")?;
                Ok(())
            }
            Err(err) => {
                if let Some(reason) = connection.close_reason() {
                    Err(map_connection_error(reason))
                } else {
                    Err(err).context("read Iroh reply")
                }
            }
        }
    };

    connection.close(VarInt::from(0u32), b"done");
    endpoint.close().await;
    result
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--peer-id") => {
            let Some(dir) = args.get(1) else {
                bail!("usage: sakti-iroh-probe --peer-id DIR");
            };
            ensure!(args.len() == 2, "unexpected extra argument {:?}", args[2]);
            let key = load_or_create_dir_identity(Path::new(dir))?;
            println!("{}", key.public());
            Ok(())
        }
        Some("--connect") => {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            rt.block_on(run_client(false, &args[1..]))
        }
        Some("--subscribe") => {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            rt.block_on(run_client(true, &args[1..]))
        }
        _ => bail!(
            "usage:\n  sakti-iroh-probe --peer-id DIR\n  sakti-iroh-probe --connect ENDPOINT_ID [SOCKET_ADDR]\n  sakti-iroh-probe --subscribe ENDPOINT_ID [SOCKET_ADDR]"
        ),
    }
}
