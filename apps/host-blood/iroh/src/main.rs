use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io::{Read, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use iroh::{
    Endpoint, EndpointAddr, EndpointId, RelayMode, SecretKey,
    endpoint::{Connection, ConnectionError, VarInt, presets},
};
use libloading::{Library, Symbol};
use tokio::{
    signal::unix::{SignalKind, signal},
    task::JoinSet,
};

mod bootstrap_contract;
mod bootstrap_db;
mod bootstrap_log;
mod bootstrap_root;
mod endpoint_identity;
mod peer_policy;
mod script_process;
mod subscription;

use bootstrap_contract::{DATA_DIR_ARG, DATABASE_FILE, PACKAGED_ARG};
use bootstrap_root::DataRoot;
use peer_policy::{PeerPolicy, TransportReport};

const ALPN: &[u8] = b"sakti/health/1";
const SUBSCRIPTION_ALPN: &[u8] = b"sakti/conversation-fixture/1";
// One line of the Blood probe envelope. The transport stays opaque: the Rust
// side only bounds the stream, never interprets the payload.
const MAX_REQUEST: usize = 64 * 1024;
const MAX_RESPONSE: usize = 1024 * 1024;
const SMOKE_TIMEOUT: Duration = Duration::from_secs(10);
// Registration resolves a checkout, runs Git plumbing and commits to SQLite.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
// The Blood clone runner has a 180-second Git deadline.
const DISPATCH_TIMEOUT: Duration = Duration::from_secs(210);
const MAX_CONNECTIONS: usize = 16;

type HandleRequest = unsafe extern "C" fn(*const u8, usize, *mut u8, usize) -> u32;
type PollSubscription =
    unsafe extern "C" fn(*const u8, usize, *mut u64, usize, *mut u8, usize) -> i32;
type ThreadEnter = unsafe extern "C" fn() -> i32;
type PlanTick = unsafe extern "C" fn(u8) -> i32;
type ThreadLeave = unsafe extern "C" fn();
type TrapCode = unsafe extern "C" fn() -> i32;

fn with_blood_thread<T>(library: &Library, call: impl FnOnce() -> T) -> Result<T> {
    let (value, trap) = unsafe {
        let enter: Symbol<ThreadEnter> = library.get(b"blood_thread_enter")?;
        let leave: Symbol<ThreadLeave> = library.get(b"blood_thread_leave")?;
        let trap_code: Symbol<TrapCode> = library.get(b"blood_last_trap_code")?;
        let status = enter();
        ensure!(
            status == 0,
            "Blood thread registration failed with code {status}"
        );
        let value = call();
        let trap = trap_code();
        leave();
        (value, trap)
    };
    ensure!(trap == 0, "Blood handler trapped with code {trap}");
    Ok(value)
}

fn dispatch(library: &Library, request: &[u8]) -> Result<Vec<u8>> {
    let mut output = vec![0; MAX_RESPONSE];
    // The locally built library implements iroh_abi.h. Buffers are disjoint
    // and remain valid for the synchronous call.
    let handle: Symbol<HandleRequest> = unsafe { library.get(b"sakti_iroh_request")? };
    let length = with_blood_thread(library, || unsafe {
        handle(
            request.as_ptr(),
            request.len(),
            output.as_mut_ptr(),
            output.len(),
        ) as usize
    })?;
    ensure!(
        (1..=output.len()).contains(&length),
        "invalid Blood response length {length}"
    );
    output.truncate(length);
    Ok(output)
}

async fn bind() -> Result<Endpoint> {
    bind_with_identity(None).await
}

async fn bind_with_identity(identity: Option<SecretKey>) -> Result<Endpoint> {
    let mut builder = Endpoint::builder(presets::Minimal);
    if let Some(identity) = identity {
        builder = builder.secret_key(identity);
    }
    Ok(builder
        .relay_mode(RelayMode::Disabled)
        .clear_ip_transports()
        .bind_addr("127.0.0.1:0".parse::<SocketAddr>()?)?
        .alpns(vec![ALPN.to_vec(), SUBSCRIPTION_ALPN.to_vec()])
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

async fn serve(connection: Connection, library: Arc<Library>) -> Result<()> {
    loop {
        let accepted = tokio::select! {
            biased;
            reason = connection.closed() => return closed(reason),
            accepted = connection.accept_bi() => {
                accepted.context("Iroh rejected a request stream")?
            }
        };
        let (mut send, mut recv) = accepted;
        let request = tokio::time::timeout(REQUEST_TIMEOUT, recv.read_to_end(MAX_REQUEST))
            .await
            .context("Iroh request body timed out")?
            .context("Iroh request exceeded the transport limit")?;
        let library = Arc::clone(&library);
        let response = tokio::task::spawn_blocking(move || dispatch(&library, &request))
            .await
            .context("Blood request task failed")??;
        tokio::time::timeout(REQUEST_TIMEOUT, send.write_all(&response))
            .await
            .context("Iroh response timed out")?
            .context("Iroh could not write the response")?;
        send.finish()?;
    }
}

async fn serve_subscription(
    connection: &Connection,
    library: &Library,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) -> Result<()> {
    let poll: Symbol<PollSubscription> = unsafe { library.get(b"sakti_iroh_poll")? };
    subscription::serve_subscription(
        connection,
        |request, state, output| {
            with_blood_thread(library, || unsafe {
                poll(
                    request.as_ptr(),
                    request.len(),
                    state.as_mut_ptr(),
                    state.len(),
                    output.as_mut_ptr(),
                    output.len(),
                )
            })
        },
        subscription::SubscriptionConfig::default(),
        async {
            let _ = shutdown.wait_for(|stopping| *stopping).await;
        },
    )
    .await?;
    Ok(())
}

async fn request(connection: &Connection, bytes: &[u8]) -> Result<serde_json::Value> {
    let response = exchange(connection, bytes).await?;
    Ok(serde_json::from_slice(&response)?)
}

async fn exchange(connection: &Connection, bytes: &[u8]) -> Result<Vec<u8>> {
    let (mut send, mut recv) = connection.open_bi().await?;
    send.write_all(bytes).await?;
    send.finish()?;
    Ok(recv.read_to_end(MAX_RESPONSE).await?)
}

async fn standalone(library: Arc<Library>, root: Option<DataRoot>) -> Result<()> {
    let policy = Arc::new(PeerPolicy::parse(
        peer_env("SAKTI_BLOOD_IROH_MODE")?.as_deref(),
        peer_env("SAKTI_BLOOD_IROH_ALLOWLIST")?.as_deref(),
        peer_env("SAKTI_BLOOD_IROH_BIND")?.as_deref(),
        peer_env("SAKTI_BLOOD_IROH_RELAY")?.as_deref(),
    )?);
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    let identity = if let Some(root) = root.as_ref() {
        bootstrap_db::prepare_database(&library, root.database())?;
        Some(endpoint_identity::load_or_create(root.path())?)
    } else {
        None
    };
    let plan_db = std::env::var_os("SAKTI_BLOOD_PLAN_DB");
    let _legacy_root;
    let _legacy_lock = if root.is_none()
        && let Some(database) = plan_db.as_ref()
    {
        let database = Path::new(database)
            .canonicalize()
            .context("open Plan database")?;
        if database.file_name() == Some(OsStr::new(DATABASE_FILE)) {
            _legacy_root =
                DataRoot::acquire(database.parent().context("missing database parent")?)?;
        }
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(database.with_extension("blood-plan.lock"))?;
        lock.try_lock()
            .context("Plan database is already in use by a Blood Host")?;
        Some(lock)
    } else {
        None
    };
    let endpoint = policy
        .bind_endpoint(identity, vec![ALPN.to_vec(), SUBSCRIPTION_ALPN.to_vec()])
        .await?;
    if policy.is_relay_only() {
        tokio::time::timeout(REQUEST_TIMEOUT, endpoint.online())
            .await
            .context("Iroh Host relay registration timed out")?;
    }
    type RecoverScripts = unsafe extern "C" fn() -> i32;
    if let Ok(recover) = unsafe { library.get::<RecoverScripts>(b"sakti_iroh_recover_scripts") } {
        ensure!(
            with_blood_thread(&library, || unsafe { recover() })? == 0,
            "Blood script recovery failed"
        );
    }
    if let Ok(adopt) = unsafe { library.get::<RecoverScripts>(b"sakti_iroh_adopt_skills") } {
        ensure!(
            with_blood_thread(&library, || unsafe { adopt() })? == 0,
            "Blood managed skill adoption failed"
        );
    }
    if plan_db.is_some() {
        plan_tick(&library, 1)?;
    }
    let address = policy.transport_report(&endpoint)?;
    let endpoint_id = address.endpoint_id.to_string();
    let direct = address.direct.map(|value| value.to_string());
    let relay = address.relay_url.map(|value| value.to_string());
    let mut startup = serde_json::json!({
        "event": "host_started",
        "endpoint_id": endpoint_id.clone(),
    });
    if let Some(direct) = direct.as_ref() {
        startup["address"] = serde_json::json!(direct);
    }
    if let Some(relay) = relay.as_ref() {
        startup["relay_url"] = serde_json::json!(relay);
    }
    println!("{}", startup);
    std::io::stdout().flush()?;
    let mut started_fields = vec![("endpoint_id", serde_json::Value::String(endpoint_id))];
    if let Some(direct) = direct {
        started_fields.push(("address", serde_json::Value::String(direct)));
    }
    if let Some(relay) = relay {
        started_fields.push(("relay_url", serde_json::Value::String(relay)));
    }
    bootstrap_log::event("host_started", started_fields);

    let stop_plan = Arc::new(AtomicBool::new(false));
    let (plan_done, mut plan_result) = tokio::sync::oneshot::channel();
    let worker_failed = Arc::new(AtomicBool::new(false));
    let worker_count =
        if plan_db.is_some() && std::env::var("SAKTI_BLOOD_MULTI_PROJECT").as_deref() == Ok("1") {
            2
        } else {
            0
        };
    let stop_worker_recovery = unsafe {
        library
            .get::<unsafe extern "C" fn()>(b"sakti_iroh_stop_worker_recovery")
            .ok()
    };
    let modes = (0..worker_count)
        .map(|_| 2)
        .chain(plan_db.as_ref().map(|_| 3))
        .chain((plan_db.is_some() && stop_worker_recovery.is_some()).then_some(5));
    let workers: Vec<_> = modes
        .map(|mode| {
            let library = Arc::clone(&library);
            let stop = Arc::clone(&stop_plan);
            let failed = Arc::clone(&worker_failed);
            std::thread::spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    if let Err(error) = plan_tick(&library, mode) {
                        failed.store(true, Ordering::Release);
                        return Err(error);
                    }
                    let interval = if mode == 5 { 500 } else { 150 };
                    std::thread::sleep(Duration::from_millis(interval));
                }
                Ok(())
            })
        })
        .collect();
    let plan = plan_db.as_ref().map(|_| {
        let library = Arc::clone(&library);
        let stop = Arc::clone(&stop_plan);
        std::thread::spawn(move || {
            let result = (|| {
                while !stop.load(Ordering::Acquire) {
                    ensure!(
                        !worker_failed.load(Ordering::Acquire),
                        "Blood background worker failed"
                    );
                    plan_tick(&library, 0)?;
                    std::thread::sleep(Duration::from_millis(150));
                }
                Ok(())
            })();
            let _ = plan_done.send(result);
        })
    });
    let mut connections = JoinSet::new();
    let (stop_subscriptions, _) = tokio::sync::watch::channel(false);
    let result = loop {
        tokio::select! {
            biased;
            _ = interrupt.recv() => {
                bootstrap_log::event("host_shutdown_requested", Vec::new());
                break Ok(());
            }
            _ = terminate.recv() => {
                bootstrap_log::event("host_shutdown_requested", Vec::new());
                break Ok(());
            }
            finished = &mut plan_result, if plan.is_some() => {
                break finished.context("Plan worker stopped").and_then(|result| result);
            }
            Some(completed) = connections.join_next() => {
                if let Err(error) = completed.context("Iroh task failed").and_then(|result| result) {
                    eprintln!("Iroh connection failed: {error:#}");
                }
            }
            incoming = endpoint.accept(), if connections.len() < MAX_CONNECTIONS => {
                let Some(incoming) = incoming else { break Err(anyhow::anyhow!("Iroh listener closed")); };
                let library = Arc::clone(&library);
                let policy = Arc::clone(&policy);
                let shutdown = stop_subscriptions.subscribe();
                connections.spawn(async move {
                    let connection = tokio::time::timeout(REQUEST_TIMEOUT, incoming)
                        .await.context("Iroh handshake timed out")??;
                    if let Err(error) = policy.admit_connection(&connection) {
                        connection.close(VarInt::from(1u32), b"peer not admitted");
                        return Err(error);
                    }
                    let result = if connection.alpn() == SUBSCRIPTION_ALPN {
                        serve_subscription(&connection, &library, shutdown).await
                    } else {
                        tokio::time::timeout(DISPATCH_TIMEOUT, serve(connection.clone(), library))
                            .await.context("Iroh request timed out")
                            .and_then(|result| result)
                    };
                    connection.close(VarInt::from(0u32), b"connection complete");
                    result
                });
            }
        }
    };
    stop_plan.store(true, Ordering::Release);
    if let Some(stop) = stop_worker_recovery {
        with_blood_thread(&library, || unsafe { stop() })?;
    }
    stop_subscriptions.send_replace(true);
    endpoint.close().await;
    connections.shutdown().await;
    script_process::shutdown();
    let background_stop = if plan_db.is_some() {
        plan_tick(&library, 4)
    } else {
        Ok(())
    };
    if let Some(plan) = plan {
        plan.join()
            .map_err(|_| anyhow::anyhow!("Plan worker panicked"))?;
    }
    for worker in workers {
        worker
            .join()
            .map_err(|_| anyhow::anyhow!("Blood background worker panicked"))??;
    }
    background_stop?;
    if result.is_ok() {
        bootstrap_log::event("host_stopped", Vec::new());
    }
    result
}

fn plan_tick(library: &Library, mode: u8) -> Result<()> {
    // Signature is verified against the generated iroh_abi.h.
    let tick: Symbol<PlanTick> = unsafe { library.get(b"sakti_iroh_plan_tick")? };
    for attempt in 0..=25 {
        let status = with_blood_thread(library, || unsafe { tick(mode) })?;
        if status >= 0 {
            return Ok(());
        }
        // The dispatcher and Worker threads share a WAL. An idle coordinator
        // tick can race a short transaction from another lane.
        if matches!(mode, 1 | 2) || attempt == 25 {
            let phase = match (mode, status) {
                (1, -11) => "delivery scheduler recovery",
                (1, -12) => "Plan recovery",
                (1, -13) => "Onboarding recovery",
                (1, -14) => "Specify recovery",
                (1, -15) => "delivery and Verify recovery",
                (1, -16) => "Build recovery",
                (1, -17) => "Code Mode approval recovery",
                (1, -18) => "Code Mode artifact recovery",
                (1, -19) => "Code Mode run recovery",
                (1, -20) => "Subagent recovery",
                (3, _) => "Captain background scheduler",
                (4, _) => "Captain background shutdown",
                (5, _) => "Worker recovery dispatcher",
                _ => "background dispatch",
            };
            anyhow::bail!("Blood Host {phase} failed (tick {mode}, status {status})");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    unreachable!("the last tick returns a result")
}

async fn connect(endpoint: Endpoint, address: EndpointAddr, bytes: &[u8]) -> Result<Vec<u8>> {
    let result = async {
        let connection = tokio::time::timeout(REQUEST_TIMEOUT, endpoint.connect(address, ALPN))
            .await
            .context("Iroh request handshake timed out")??;
        let result = tokio::time::timeout(DISPATCH_TIMEOUT, exchange(&connection, bytes)).await;
        connection.close(VarInt::from(0u32), b"request complete");
        result.context("Iroh request timed out")?
    }
    .await;
    endpoint.close().await;
    result
}

async fn subscribe(endpoint: Endpoint, address: EndpointAddr, bytes: &[u8]) -> Result<()> {
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let result = async {
        let connection = tokio::time::timeout(
            REQUEST_TIMEOUT,
            endpoint.connect(address, SUBSCRIPTION_ALPN),
        )
        .await
        .context("Iroh subscription handshake timed out")??;
        let (mut send, mut recv) = connection.open_bi().await?;
        send.write_all(bytes).await?;
        send.finish()?;
        loop {
            let next = tokio::select! {
                _ = terminate.recv() => break,
                _ = interrupt.recv() => break,
                next = recv.read_chunk(MAX_RESPONSE) => next?,
            };
            let Some(chunk) = next else { break };
            let mut stdout = std::io::stdout().lock();
            stdout.write_all(&chunk)?;
            stdout.flush()?;
        }
        connection.close(VarInt::from(0u32), b"subscription complete");
        Ok(())
    }
    .await;
    endpoint.close().await;
    result
}

/// One connection, one JSON request, one JSON response. The transport only
/// carries bytes; the Blood library owns the envelope and the response body.
async fn forward(library: Arc<Library>, request_bytes: &[u8]) -> Result<Vec<u8>> {
    let server = bind().await?;
    let client = bind().await?;
    let address = loopback_address(&server)?;
    let listener = async {
        let incoming = server.accept().await.context("Iroh listener closed")?;
        serve(incoming.await?, library).await
    };
    let probe = async {
        let connection = client.connect(address, ALPN).await?;
        let response = exchange(&connection, request_bytes).await?;
        connection.close(VarInt::from(0u32), b"request complete");
        Ok::<Vec<u8>, anyhow::Error>(response)
    };
    let result = tokio::time::timeout(DISPATCH_TIMEOUT, async {
        tokio::try_join!(listener, probe)
    })
    .await;
    tokio::join!(client.close(), server.close());
    let (_, response) = result.context("Iroh request timed out")??;
    Ok(response)
}

async fn smoke(library: Arc<Library>) -> Result<()> {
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

struct ServeArgs {
    packaged: bool,
    data_dir: Option<PathBuf>,
}

struct StoragePaths {
    data: PathBuf,
    log: Option<PathBuf>,
}

fn parse_serve_args(args: &mut Vec<OsString>) -> Result<Option<ServeArgs>> {
    if !args.get(1).is_some_and(|flag| flag == "--serve") {
        return Ok(None);
    }
    let mut packaged = false;
    let mut data_dir = None;
    let mut index = 2;
    while index < args.len() {
        let flag = &args[index];
        if flag.as_os_str() == OsStr::new(PACKAGED_ARG) {
            ensure!(!packaged, "duplicate {PACKAGED_ARG}");
            packaged = true;
            index += 1;
        } else if flag.as_os_str() == OsStr::new(DATA_DIR_ARG) {
            ensure!(data_dir.is_none(), "duplicate {DATA_DIR_ARG}");
            let value = args
                .get(index + 1)
                .context("expected a directory after --data-dir")?;
            ensure!(!value.is_empty(), "Host data directory must not be empty");
            data_dir = Some(PathBuf::from(value));
            index += 2;
        } else {
            bail!("unknown argument {flag:?}; expected --serve [--packaged] [--data-dir DIR]");
        }
    }
    args.truncate(2);
    Ok(Some(ServeArgs { packaged, data_dir }))
}

fn storage_paths(data_dir: Option<OsString>, home: Option<OsString>) -> Result<StoragePaths> {
    if let Some(path) = data_dir {
        if path.is_empty() {
            bail!("SAKTI_HOST_DATA_DIR must not be empty");
        }
        let data = std::path::absolute(path)
            .map_err(|error| anyhow!("Could not resolve Host data path: {error}"))?;
        return Ok(StoragePaths { data, log: None });
    }
    let root = home
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .context("Set SAKTI_HOST_DATA_DIR or an absolute HOME")?
        .join(".sakti");
    Ok(StoragePaths {
        data: root.join("host"),
        log: Some(root.join("logs").join("host.ndjson")),
    })
}

#[cfg(test)]
mod bootstrap_args_tests {
    use super::*;

    #[test]
    fn packaged_launcher_and_fixture_flags_are_distinct() {
        let mut args = ["lib.so", "--serve", "--packaged", "--data-dir", "/data"]
            .map(OsString::from)
            .to_vec();
        let options = parse_serve_args(&mut args).unwrap().unwrap();
        assert!(options.packaged);
        assert_eq!(options.data_dir.as_deref(), Some(Path::new("/data")));
        assert_eq!(args, ["lib.so", "--serve"]);

        let mut fixture = ["lib.so", "--serve"].map(OsString::from).to_vec();
        let options = parse_serve_args(&mut fixture).unwrap().unwrap();
        assert!(!options.packaged);
        assert!(options.data_dir.is_none());
        fixture.push("--data-dir".into());
        assert!(parse_serve_args(&mut fixture).is_err());
    }

    #[test]
    fn storage_paths_match_rust_host_defaults_and_overrides() {
        let defaults = storage_paths(None, Some("/home/fixture".into())).unwrap();
        assert_eq!(defaults.data, Path::new("/home/fixture/.sakti/host"));
        assert_eq!(
            defaults.log.as_deref(),
            Some(Path::new("/home/fixture/.sakti/logs/host.ndjson")),
        );
        let explicit = storage_paths(Some("/custom".into()), None).unwrap();
        assert_eq!(explicit.data, Path::new("/custom"));
        assert!(explicit.log.is_none());
        assert!(storage_paths(Some("".into()), Some("/home/fixture".into())).is_err());
        assert!(storage_paths(None, Some("relative-home".into())).is_err());
    }
}

fn main() -> ExitCode {
    match run_main() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            bootstrap_log::ensure_initialized();
            bootstrap_log::error(
                "host_failed",
                vec![("error", serde_json::Value::String(format!("{error:#}")))],
            );
            eprintln!("Error: {error:?}");
            ExitCode::FAILURE
        }
    }
}

fn run_main() -> Result<()> {
    let mut args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let serve = parse_serve_args(&mut args)?;
    let mut root = None;
    if let Some(serve) = serve {
        let ServeArgs { packaged, data_dir } = serve;
        let storage = if let Some(path) = data_dir {
            Some((path, None))
        } else if std::env::var_os("SAKTI_HOST_DATA_DIR").is_some() || packaged {
            let StoragePaths { data, log } = storage_paths(
                std::env::var_os("SAKTI_HOST_DATA_DIR"),
                std::env::var_os("HOME"),
            )?;
            Some((data, log))
        } else {
            None
        };
        if let Some((data, log)) = storage {
            match log {
                Some(path) => {
                    let file = bootstrap_log::open_log(&path).map_err(|error| {
                        anyhow!("Could not open the production Host log: {error}")
                    })?;
                    bootstrap_log::initialize(Some(file));
                }
                None => bootstrap_log::initialize(None),
            }
            let acquired = DataRoot::acquire(&data)?;
            configure_data_root(&acquired);
            root = Some(acquired);
        }
    }
    // Keep native code loaded until every runtime thread has exited,
    // including blocking request threads with Blood thread-local state.
    let mut loaded_library = None;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(run(args, root, &mut loaded_library));
    drop(runtime);
    result
}

fn configure_data_root(root: &DataRoot) {
    // SAFETY: main calls this before any runtime threads or Blood library exist.
    unsafe {
        std::env::set_var("SAKTI_BLOOD_DATA_DIR", root.path());
        for key in [
            "SAKTI_BLOOD_PROJECT_DB",
            "SAKTI_BLOOD_PLAN_DB",
            "SAKTI_BLOOD_BUILD_DB",
        ] {
            std::env::set_var(key, root.database());
        }
        for key in [
            "SAKTI_BLOOD_SPECIFY",
            "SAKTI_BLOOD_BUILD",
            "SAKTI_BLOOD_MULTI_PROJECT",
            "SAKTI_BLOOD_VERIFY",
            "SAKTI_BLOOD_MERGE",
        ] {
            std::env::set_var(key, "1");
        }
    }
}

async fn run(
    args: Vec<OsString>,
    root: Option<DataRoot>,
    loaded_library: &mut Option<Arc<Library>>,
) -> Result<()> {
    let mut args = args.into_iter();
    let path = args.next().context("expected path to libhost_blood.so")?;
    if path == "--peer-id" {
        let directory = args.next().context("expected identity directory")?;
        ensure!(args.next().is_none(), "unexpected extra argument");
        let root = DataRoot::acquire(Path::new(&directory))?;
        println!(
            "{}",
            endpoint_identity::load_or_create(root.path())?.public()
        );
        return Ok(());
    }
    if path == "--connect" || path == "--subscribe" {
        let peer: EndpointId = args
            .next()
            .and_then(|value| value.into_string().ok())
            .context("expected endpoint ID")?
            .parse()?;
        let socket: Option<SocketAddr> = args
            .next()
            .map(|value| {
                let text = value.to_str().context("socket address must be UTF-8")?;
                text.parse().context("invalid Iroh socket address")
            })
            .transpose()?;
        ensure!(args.next().is_none(), "unexpected extra argument");
        let identity_root = std::env::var_os("SAKTI_BLOOD_IROH_CLIENT_DIR")
            .map(|directory| DataRoot::acquire(Path::new(&directory)))
            .transpose()?;
        let relay = peer_env("SAKTI_BLOOD_IROH_CLIENT_RELAY")?;
        let mut address = TransportReport {
            endpoint_id: peer,
            direct: socket,
            relay_url: None,
        };
        let endpoint = if let Some(root) = identity_root {
            let identity = endpoint_identity::load_or_create(root.path())?;
            drop(root);
            let policy = match socket {
                Some(socket) => {
                    let bind = if socket.is_ipv4() {
                        "0.0.0.0:0"
                    } else {
                        "[::]:0"
                    };
                    PeerPolicy::parse_remote(&peer.to_string(), bind, relay.as_deref())?
                }
                None => PeerPolicy::parse_relay_only(
                    &peer.to_string(),
                    relay
                        .as_deref()
                        .context("a relay-only dial requires SAKTI_BLOOD_IROH_CLIENT_RELAY")?,
                )?,
            };
            address.relay_url = policy.relay_url().cloned();
            let endpoint = policy.bind_endpoint(Some(identity), vec![]).await?;
            if policy.is_relay_only() {
                tokio::time::timeout(REQUEST_TIMEOUT, endpoint.online())
                    .await
                    .context("Iroh client relay registration timed out")?;
            }
            endpoint
        } else {
            ensure!(
                relay.is_none() && socket.is_some_and(|socket| socket.ip().is_loopback()),
                "a remote or relay connection requires SAKTI_BLOOD_IROH_CLIENT_DIR"
            );
            bind().await?
        };
        let address = address.endpoint_addr();
        let bytes = read_request()?;
        if path == "--subscribe" {
            return subscribe(endpoint, address, &bytes).await;
        }
        return print_response(&connect(endpoint, address, &bytes).await?);
    }
    let mode = match args.next() {
        None => None,
        Some(flag) if flag == OsStr::new("--request") || flag == OsStr::new("--serve") => {
            Some(flag)
        }
        Some(flag) => bail!("unknown argument {:?}; expected --request or --serve", flag),
    };
    ensure!(args.next().is_none(), "unexpected extra argument");
    let path = Path::new(&path).canonicalize()?;
    // The caller supplies the locally built Blood library.
    let library = Arc::new(unsafe { Library::new(path)? });
    *loaded_library = Some(Arc::clone(&library));
    type InstallScriptProcess = unsafe extern "C" fn(u64);
    if mode.as_deref() == Some(OsStr::new("--serve"))
        && let Ok(install) =
            unsafe { library.get::<InstallScriptProcess>(b"sakti_iroh_script_bridge") }
    {
        with_blood_thread(&library, || unsafe {
            install(script_process::dispatch as *const () as usize as u64)
        })?;
    }
    match mode.as_deref().and_then(OsStr::to_str) {
        Some("--serve") => standalone(library, root).await,
        Some("--request") => print_response(&forward(library, &read_request()?).await?),
        _ => smoke(library).await,
    }
}

fn peer_env(key: &str) -> Result<Option<String>> {
    std::env::var_os(key)
        .map(|value| {
            value
                .into_string()
                .map_err(|_| anyhow::anyhow!("{key} must be UTF-8"))
        })
        .transpose()
}

fn print_response(response: &[u8]) -> Result<()> {
    serde_json::from_slice::<serde_json::Value>(response).context("Blood response is not JSON")?;
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(response)?;
    stdout.write_all(b"\n")?;
    stdout.flush()?;
    Ok(())
}
