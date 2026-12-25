use std::{ffi::OsStr, io::Read, net::SocketAddr, path::Path, time::Duration};

use anyhow::{Context, Result, bail, ensure};
use iroh::{
    Endpoint, EndpointAddr, RelayMode,
    endpoint::{Connection, ConnectionError, VarInt, presets},
};
use libloading::{Library, Symbol};

const ALPN: &[u8] = b"sakti/health/1";
// One line of the Blood probe envelope. The transport stays opaque: the Rust
// side only bounds the stream, never interprets the payload.
const MAX_REQUEST: usize = 64 * 1024;
const MAX_RESPONSE: usize = 1024 * 1024;
const SMOKE_TIMEOUT: Duration = Duration::from_secs(10);
// Registration resolves a checkout, runs Git plumbing and commits to SQLite.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

type HandleRequest = unsafe extern "C" fn(*const u8, usize, *mut u8, usize) -> u32;
type ThreadEnter = unsafe extern "C" fn() -> i32;
type ThreadLeave = unsafe extern "C" fn();
type TrapCode = unsafe extern "C" fn() -> i32;

fn dispatch(library: &Library, request: &[u8]) -> Result<Vec<u8>> {
    let mut output = vec![0; MAX_RESPONSE];
    // The locally built library must implement the signatures in iroh_abi.h.
    // The slices are disjoint and remain valid for the synchronous call.
    let (length, trap) = unsafe {
        let handle: Symbol<HandleRequest> = library.get(b"sakti_iroh_request")?;
        let enter: Symbol<ThreadEnter> = library.get(b"blood_thread_enter")?;
        let leave: Symbol<ThreadLeave> = library.get(b"blood_thread_leave")?;
        let trap_code: Symbol<TrapCode> = library.get(b"blood_last_trap_code")?;
        let status = enter();
        ensure!(
            status == 0,
            "Blood thread registration failed with code {status}"
        );
        let length = handle(
            request.as_ptr(),
            request.len(),
            output.as_mut_ptr(),
            output.len(),
        );
        let trap = trap_code();
        leave();
        (length as usize, trap)
    };
    ensure!(trap == 0, "Blood handler trapped with code {trap}");
    ensure!(
        (1..=output.len()).contains(&length),
        "invalid Blood response length {length}"
    );
    output.truncate(length);
    Ok(output)
}

async fn bind() -> Result<Endpoint> {
    Ok(Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .clear_ip_transports()
        .bind_addr("127.0.0.1:0".parse::<SocketAddr>()?)?
        .alpns(vec![ALPN.to_vec()])
        .bind()
        .await?)
}

fn loopback_address(server: &Endpoint) -> Result<EndpointAddr> {
    let socket = server
        .bound_sockets()
        .into_iter()
        .find(|socket| socket.ip().is_loopback())
        .context("Iroh did not bind a loopback socket")?;
    Ok(EndpointAddr::new(server.id()).with_ip_addr(socket))
}

/// A request is one bidirectional stream. The peer ends the connection with
/// application close code zero once it has its reply; anything else is a fault.
fn closed(reason: ConnectionError) -> Result<()> {
    match reason {
        ConnectionError::ApplicationClosed(close) if close.error_code == VarInt::from(0u32) => {
            Ok(())
        }
        ConnectionError::LocallyClosed => Ok(()),
        other => Err(anyhow::anyhow!("Iroh connection closed: {other}")),
    }
}

async fn serve(connection: Connection, library: &Library) -> Result<()> {
    loop {
        let accepted = tokio::select! {
            biased;
            reason = connection.closed() => return closed(reason),
            accepted = connection.accept_bi() => {
                accepted.context("Iroh rejected a request stream")?
            }
        };
        let (mut send, mut recv) = accepted;
        let request = recv
            .read_to_end(MAX_REQUEST)
            .await
            .context("Iroh request exceeded the transport limit")?;
        let response = dispatch(library, &request)?;
        send.write_all(&response)
            .await
            .context("Iroh could not write the response")?;
        send.finish()?;
    }
}

async fn request(connection: &Connection, bytes: &[u8]) -> Result<serde_json::Value> {
    let (mut send, mut recv) = connection.open_bi().await?;
    send.write_all(bytes).await?;
    send.finish()?;
    let response = recv.read_to_end(MAX_RESPONSE).await?;
    Ok(serde_json::from_slice(&response)?)
}

/// One connection, one JSON request, one JSON response. The transport only
/// carries bytes; the Blood library owns the envelope and the response body.
async fn forward(library: &Library, request_bytes: &[u8]) -> Result<Vec<u8>> {
    let server = bind().await?;
    let client = bind().await?;
    let address = loopback_address(&server)?;
    let listener = async {
        let incoming = server.accept().await.context("Iroh listener closed")?;
        serve(incoming.await?, library).await
    };
    let probe = async {
        let connection = client.connect(address, ALPN).await?;
        let (mut send, mut recv) = connection.open_bi().await?;
        send.write_all(request_bytes).await?;
        send.finish()?;
        let response = recv.read_to_end(MAX_RESPONSE).await?;
        connection.close(VarInt::from(0u32), b"request complete");
        Ok::<Vec<u8>, anyhow::Error>(response)
    };
    let result =
        tokio::time::timeout(REQUEST_TIMEOUT, async { tokio::try_join!(listener, probe) }).await;
    tokio::join!(client.close(), server.close());
    let (_, response) = result.context("Iroh request timed out")??;
    Ok(response)
}

async fn smoke(library: &Library) -> Result<()> {
    let server = bind().await?;
    let client = bind().await?;
    let address = loopback_address(&server)?;
    let listener = async {
        let incoming = server.accept().await.context("Iroh listener closed")?;
        serve(incoming.await?, library).await
    };
    let probe = async {
        let connection = client.connect(address, ALPN).await?;
        let health = request(&connection, b"health").await?;
        ensure!(
            health == serde_json::json!({"protocol_version": 1, "status": "ok"}),
            "unexpected health response {health}"
        );
        let unknown = request(&connection, b"unknown").await?;
        ensure!(
            unknown == serde_json::json!({"error": "unknown_request"}),
            "unexpected error response {unknown}"
        );
        connection.close(VarInt::from(0u32), b"smoke test complete");
        Ok(())
    };
    let result =
        tokio::time::timeout(SMOKE_TIMEOUT, async { tokio::try_join!(listener, probe) }).await;
    tokio::join!(client.close(), server.close());
    result.context("Iroh smoke test timed out")??;
    println!("Iroh health and unknown-request checks passed");
    Ok(())
}

/// Reads the whole request but never more than its transport bound, so an
/// oversized or endless producer still exits with a diagnostic.
fn read_request() -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .lock()
        .take(MAX_REQUEST as u64 + 1)
        .read_to_end(&mut bytes)
        .context("could not read the request from stdin")?;
    ensure!(!bytes.is_empty(), "expected a JSON request on stdin");
    ensure!(
        bytes.len() <= MAX_REQUEST,
        "request exceeds the {MAX_REQUEST} byte transport limit"
    );
    Ok(bytes)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let path = args.next().context("expected path to libhost_blood.so")?;
    let mode = match args.next() {
        None => false,
        Some(flag) if flag == OsStr::new("--request") => true,
        Some(flag) => bail!("unknown argument {:?}; expected --request", flag),
    };
    ensure!(args.next().is_none(), "unexpected extra argument");
    let path = Path::new(&path).canonicalize()?;
    // The caller supplies the locally built Blood library.
    let library = unsafe { Library::new(path)? };
    if mode {
        let bytes = read_request()?;
        let response = forward(&library, &bytes).await?;
        // A reply that is not JSON means the library broke its own envelope.
        serde_json::from_slice::<serde_json::Value>(&response)
            .context("Blood response is not JSON")?;
        use std::io::Write;
        let mut stdout = std::io::stdout().lock();
        stdout.write_all(&response)?;
        stdout.write_all(b"\n")?;
        stdout.flush()?;
        Ok(())
    } else {
        smoke(&library).await
    }
}
