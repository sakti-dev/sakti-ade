//! Lossy evidence only. One physical turn owns its producer; granted bridges clone the
//! same handle. Producers never call SQLite, wait for a writer or grant execution.
use super::{Policy, connect_sqlite, now, queries};
use reylo::sqlx::{self, Connection as _, SqliteConnection};
use serde_json::{Value, json};
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicI64, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{runtime, sync::mpsc, time::timeout};

const PAYLOAD: usize = 64 * 1024;
const OP_BYTES: usize = 2 * 1024 * 1024;
const MAX_SEQ: i64 = 4096;
const PREVIEW: usize = 16 * 1024;
const MARK: &str = "[redacted]";
const CUT: &str = "… [truncated]";

struct Limit(usize);
impl Write for Limit {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.0 = self
            .0
            .checked_sub(b.len())
            .ok_or(io::ErrorKind::InvalidData)?;
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

// No allocation proportional to an over-limit result, including in the chat preview.
fn fits(v: &Value, n: usize) -> bool {
    serde_json::to_writer(Limit(n), v).is_ok()
}
fn sensitive_key(s: &str) -> bool {
    let k = s.to_ascii_lowercase().replace(['-', '_', ' '], "");
    [
        "authorization",
        "token",
        "password",
        "passwd",
        "secret",
        "apikey",
        "cookie",
        "credential",
        "privatekey",
        "accesskey",
        "reasoningcontent",
        "thoughtsignature",
        "encryptedcontent",
        "passphrase",
        "authheader",
        "accesstoken",
        "refreshkey",
    ]
    .iter()
    .any(|v| k.contains(v))
        || s == "_meta"
        || matches!(
            k.as_str(),
            "auth"
                | "env"
                | "environment"
                | "headers"
                | "reasoning"
                | "thinking"
                | "signature"
                | "cwd"
                | "homedir"
                | "profilepath"
                | "_meta"
        )
}
fn risky(s: &str, root: &Path, hide_home_paths: bool) -> bool {
    let t = s.to_ascii_lowercase();
    let markers = [
        "authorization",
        "bearer ",
        "basic ",
        "token=",
        "token:",
        "token\"",
        "token'",
        "password",
        "passwd",
        "api_key",
        "api-key",
        "apikey",
        "api key",
        "client_secret",
        "clientsecret",
        "secret=",
        "secret:",
        "secret\"",
        "secret'",
        "cookie:",
        "cookie=",
        "cookie\"",
        "cookie'",
        "auth\"",
        "auth'",
        "auth=",
        "auth:",
        "credential=",
        "sk-",
        "ghp_",
        "ghs_",
        "github_pat_",
        "glpat-",
        "aiza",
        "sk_live_",
        "rk_live_",
        "xoxa-",
        "xoxs-",
        "xoxb-",
        "xoxp-",
        "akia",
        "asia",
        "eyj",
        "private_key",
        "access_key",
        "refresh_token",
        "access_token",
        "auth_token",
        "auth-token",
        "client-secret",
        "service_account",
        "set-cookie",
        "mistral_api",
        "openai_api",
        "-----begin",
        "/.config/",
        "/.ssh/",
        "/.aws/",
        "file://",
    ];
    (!root.as_os_str().is_empty() && root.to_str().is_some_and(|r| s.contains(r)))
        || (hide_home_paths && (t.contains("/home/") || t.contains("/users/")))
        || markers.iter().any(|p| t.contains(p))
        || t.split_whitespace()
            .any(|s| s.contains("://") && s.contains('@'))
}
fn private_block(v: &Value) -> bool {
    matches!(
        v.get("type").and_then(Value::as_str),
        Some(
            "thinking"
                | "redacted_thinking"
                | "reasoning"
                | "analysis"
                | "reasoning_content"
                | "reasoning_text"
                | "encrypted_reasoning"
        )
    )
}
fn scrub(v: &mut Value, root: &Path, changed: &mut bool) {
    if private_block(v) {
        *v = Value::from(MARK);
        *changed = true;
        return;
    }
    match v {
        Value::Object(m) => {
            m.retain(|k, _| {
                let ok = !risky(k, root, true);
                *changed |= !ok;
                ok
            });
            for (k, v) in m {
                if sensitive_key(k) {
                    *v = Value::from(MARK);
                    *changed = true
                } else {
                    scrub(v, root, changed)
                }
            }
        }
        Value::Array(a) => {
            for v in a {
                scrub(v, root, changed)
            }
        }
        Value::String(s) if risky(s, root, true) => {
            *s = MARK.into();
            *changed = true
        }
        _ => {}
    }
}
pub(crate) fn sanitized(v: &Value, root: &Path) -> (Value, bool, bool) {
    if !fits(v, PAYLOAD) {
        return (Value::Null, false, true);
    }
    let mut v = v.clone();
    let mut redacted = false;
    scrub(&mut v, root, &mut redacted);
    if !fits(&v, PAYLOAD) {
        return (Value::Null, redacted, true);
    }
    (v, redacted, false)
}
// Write a human preview, not a JSON document. Stop traversing at the byte limit;
// in particular serializing a 100 MiB string/array must not allocate 100 MiB.
struct Prefix(Vec<u8>);
impl Write for Prefix {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let n = b.len().min(PREVIEW - self.0.len());
        self.0.extend_from_slice(&b[..n]);
        if n < b.len() {
            Err(io::ErrorKind::WriteZero.into())
        } else {
            Ok(n)
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn head(s: &str, n: usize) -> &str {
    let mut end = s.len().min(n);
    while !s.is_char_boundary(end) {
        end -= 1
    }
    &s[..end]
}
fn write_str(w: &mut Prefix, s: &str, root: &Path, quoted: bool) -> io::Result<()> {
    let part = head(s, PREVIEW + 256);
    // Ordinary checkout paths are useful when displaying a tool result in chat.
    if risky(part, root, false) {
        return if quoted {
            serde_json::to_writer(w, MARK).map_err(io::Error::other)
        } else {
            w.write_all(MARK.as_bytes())
        };
    }
    if quoted {
        serde_json::to_writer(&mut *w, part).map_err(io::Error::other)?
    } else {
        w.write_all(part.as_bytes())?
    }
    if part.len() < s.len() {
        Err(io::ErrorKind::WriteZero.into())
    } else {
        Ok(())
    }
}
fn write_value(w: &mut Prefix, v: &Value, root: &Path) -> io::Result<()> {
    if private_block(v) {
        return write_str(w, MARK, root, true);
    }
    match v {
        Value::Object(m) => {
            w.write_all(b"{")?;
            let mut first = true;
            for (i, (k, val)) in m.iter().enumerate() {
                if i >= 4096 {
                    return Err(io::ErrorKind::WriteZero.into());
                }
                if k.len() > 1024 || risky(k, root, false) {
                    continue;
                }
                if !first {
                    w.write_all(b",")?;
                }
                first = false;
                write_str(w, k, root, true)?;
                w.write_all(b":")?;
                if sensitive_key(k) {
                    write_str(w, MARK, root, true)?
                } else {
                    write_value(w, val, root)?
                }
            }
            w.write_all(b"}")
        }
        Value::Array(a) => {
            w.write_all(b"[")?;
            for (i, val) in a.iter().enumerate() {
                if i != 0 {
                    w.write_all(b",")?
                }
                write_value(w, val, root)?
            }
            w.write_all(b"]")
        }
        Value::String(s) => write_str(w, s, root, true),
        _ => serde_json::to_writer(w, v).map_err(io::Error::other),
    }
}
fn finish_preview(buf: Prefix, cut: bool) -> String {
    // In the cut case the last UTF-8 scalar may be partial.
    let bytes = buf.0;
    let valid = std::str::from_utf8(&bytes)
        .unwrap_or_else(|e| std::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap_or_default());
    if cut {
        format!("{}{CUT}", head(valid, PREVIEW - CUT.len()))
    } else {
        valid.to_owned()
    }
}
pub(crate) fn preview(v: &Value, root: &Path, text: bool) -> String {
    if text && let Some(s) = v.as_str() {
        return text_preview(s, root);
    }
    let mut buf = Prefix(Vec::new());
    let cut = write_value(&mut buf, v, root).is_err();
    finish_preview(buf, cut)
}
pub(crate) fn diagnostic_text(s: &str) -> String {
    if risky(s, Path::new(""), true) {
        return MARK.into();
    }
    let visible: String = s
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let prefix = head(visible.trim(), 1024);
    if prefix.len() < visible.trim().len() {
        format!("{prefix}…")
    } else {
        prefix.into()
    }
}

pub(crate) fn text_preview(s: &str, root: &Path) -> String {
    let mut buf = Prefix(Vec::new());
    let cut = write_str(&mut buf, s, root, false).is_err();
    finish_preview(buf, cut)
}

#[derive(Clone)]
pub(crate) struct Trace(Arc<Shared>);
struct Shared {
    overflow: Option<(String, &'static str)>,
    root: PathBuf,
    tx: mpsc::Sender<Row>,
    seq: Mutex<Cursor>,
    gap: Arc<AtomicI64>,
}
#[derive(Default)]
struct Cursor {
    terminal: bool,
    awaiting_prompt: bool,
    seq: i64,
    bytes: usize,
    tentative: Option<Vec<Row>>,
}
struct Row {
    n: i64,
    body: String,
    end: bool,
}
// An adapter is the single owner of the observation lifetime. A still-retained bridge
// does not postpone the explicit interruption witness after the adapter has exited.
pub(crate) struct AdapterTrace(pub(crate) Trace);
impl std::ops::Deref for AdapterTrace {
    type Target = Trace;
    fn deref(&self) -> &Trace {
        &self.0
    }
}
impl Drop for AdapterTrace {
    fn drop(&mut self) {
        let shared = &self.0.0;
        let Ok(mut c) = shared.seq.lock() else { return };
        if let Some(rows) = c.tentative.take()
            && let Some(row) = rows.first()
        {
            shared.gap.store(row.n, Ordering::Release);
            return;
        }
        if !c.terminal && c.seq > 0 {
            let _ = shared
                .gap
                .compare_exchange(0, c.seq + 1, Ordering::AcqRel, Ordering::Acquire);
        }
    }
}
type LostStream = (PathBuf, String, &'static str);
struct WriterRuntime {
    handle: runtime::Handle,
    overflow: mpsc::Sender<LostStream>,
}

fn writer_runtime() -> Option<&'static WriterRuntime> {
    static WRITER_RUNTIME: OnceLock<Option<WriterRuntime>> = OnceLock::new();
    WRITER_RUNTIME
        .get_or_init(|| {
            let runtime = runtime::Builder::new_current_thread()
                .enable_time()
                .build()
                .ok()?;
            let handle = runtime.handle().clone();
            let (overflow, rx) = mpsc::channel(64);
            // Capture can outlive the runtime hosting the adapter that produced it.
            std::thread::Builder::new()
                .name("sakti-inspect".into())
                .spawn(move || runtime.block_on(write_overflows(rx)))
                .ok()?;
            Some(WriterRuntime { handle, overflow })
        })
        .as_ref()
}

async fn write_overflows(mut rx: mpsc::Receiver<LostStream>) {
    while let Some((path, id, runtime)) = rx.recv().await {
        let save = async {
            let mut db = connect_sqlite(&path, Policy::Worker).await?;
            let mut tx = db.begin().await?;
            queries::insert_raw_operation::Query {
                operation_id: &id,
                runtime,
                closed: 1,
            }
            .run(&mut *tx)
            .await?;
            queries::insert_raw_event::Query {
                operation_id: &id,
                seq: 1,
                event: &gap_body(1),
            }
            .run(&mut *tx)
            .await?;
            tx.commit().await
        };
        let _ = save.await;
    }
}
static WRITERS: AtomicUsize = AtomicUsize::new(0);
struct Slot;
impl Drop for Slot {
    fn drop(&mut self) {
        WRITERS.fetch_sub(1, Ordering::AcqRel);
    }
}
impl Trace {
    pub(crate) fn new(root: &Path, id: &str, runtime: &str) -> Option<Self> {
        let runtime = match runtime {
            "pi" => "pi",
            "codex" => "codex",
            "mistral-vibe" => "mistral-vibe",
            _ => return None,
        };
        if uuid::Uuid::parse_str(id).ok()?.to_string() != id {
            return None;
        }
        let writer_runtime = writer_runtime()?;
        if WRITERS
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < 64).then_some(n + 1)
            })
            .is_err()
        {
            let (tx, _rx) = mpsc::channel(1);
            return Some(Self(Arc::new(Shared {
                root: root.to_owned(),
                overflow: Some((id.into(), runtime)),
                tx,
                seq: Mutex::new(Cursor {
                    awaiting_prompt: true,
                    ..Default::default()
                }),
                gap: Arc::default(),
            })));
        }
        let slot = Slot;
        let (tx, rx) = mpsc::channel(32);
        let gap = Arc::new(AtomicI64::new(0));
        let last = gap.clone();
        let path = root.join("host.sqlite3");
        let operation = id.to_owned();
        drop(writer_runtime.handle.spawn(async move {
            let _slot = slot;
            let _ = writer(&path, &operation, runtime, rx, &last).await;
        }));
        Some(Self(Arc::new(Shared {
            overflow: None,
            root: root.to_owned(),
            tx,
            seq: Mutex::new(Cursor {
                awaiting_prompt: true,
                ..Default::default()
            }),
            gap,
        })))
    }
    // Codex permits notices before the turn/start reply. Assign their sequence and time now,
    // but persist nothing (even from a concurrent bridge) until the turn binding is proven.
    pub(crate) fn tentative(&self) {
        if let Ok(mut cur) = self.0.seq.lock() {
            cur.tentative = Some(Vec::new());
        }
    }
    pub(crate) fn accepted(&self) {
        let Ok(mut cur) = self.0.seq.lock() else {
            return;
        };
        for row in cur.tentative.take().into_iter().flatten() {
            let n = row.n;
            if self.0.tx.try_send(row).is_err() {
                self.0.gap.store(n, Ordering::Release);
                break;
            }
        }
    }
    // The observation sequence and enqueue are one critical section, including for concurrent
    // nested calls. The background thread never takes this lock. A full lane reserves one gap.
    #[allow(
        clippy::too_many_arguments,
        reason = "Wire label, direction and correlation are distinct evidence"
    )]
    pub(crate) fn record(
        &self,
        channel: &str,
        direction: &str,
        kind: &str,
        label: &str,
        script: Option<&str>,
        call: Option<&Value>,
        payload: &Value,
    ) {
        let Ok(mut cur) = self.0.seq.lock() else {
            return;
        };
        if self.0.gap.load(Ordering::Acquire) != 0 {
            return;
        }
        if cur.awaiting_prompt {
            if kind != "prompt" {
                return;
            }
            cur.awaiting_prompt = false;
            if let Some((id, rt)) = &self.0.overflow {
                self.0.gap.store(1, Ordering::Release);
                if let Some(runtime) = writer_runtime() {
                    let _ = runtime.overflow.try_send((
                        self.0.root.join("host.sqlite3"),
                        id.clone(),
                        rt,
                    ));
                }
                return;
            }
        }
        let n = cur.seq + 1;
        let (v, mut redacted, truncated) = sanitized(payload, &self.0.root);
        let safe_id = |s: &str| {
            s.len() <= 128
                && !s.is_empty()
                && !s.chars().any(char::is_control)
                && !risky(s, &self.0.root, true)
        };
        let call = call.and_then(|c| match c {
            Value::String(s) if safe_id(s) => Some(s.clone()),
            Value::Number(n) if n.is_i64() || n.is_u64() => Some(n.to_string()),
            _ => {
                redacted = true;
                None
            }
        });
        let script = script.and_then(|s| {
            if safe_id(s) {
                Some(s)
            } else {
                redacted = true;
                None
            }
        });
        let label = if safe_id(label) {
            label
        } else {
            redacted = true;
            "runtime event"
        };
        let body=json!({"seq":n,"observed_ms":now().max(1),"channel":channel,"direction":direction,"kind":kind,
            "label":label,"script_id":script,"call_id":call,"payload":v,"redacted":redacted,"truncated":truncated}).to_string();
        let bytes = body.len();
        if n >= MAX_SEQ || cur.bytes + bytes > OP_BYTES - 512 {
            self.0.gap.store(n, Ordering::Release);
            return;
        }
        let row = Row {
            n,
            body,
            end: kind == "turn_end",
        };
        let saved = if let Some(staged) = cur.tentative.as_mut() {
            if staged.len() < 32 {
                staged.push(row);
                true
            } else {
                false
            }
        } else {
            self.0.tx.try_send(row).is_ok()
        };
        if saved {
            cur.seq = n;
            cur.bytes += bytes;
            cur.terminal |= kind == "turn_end";
        } else {
            self.0.gap.store(n, Ordering::Release);
        }
    }
}
fn gap_body(n: i64) -> String {
    json!({"seq":n,"observed_ms":now().max(1),"channel":"adapter","direction":null,"kind":"capture_gap",
        "label":"Observation interrupted or capacity reached","script_id":null,"call_id":null,"payload":null,"redacted":false,"truncated":false}).to_string()
}
async fn gap(db: &mut SqliteConnection, id: &str, n: i64) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    queries::insert_raw_event::Query {
        operation_id: id,
        seq: n,
        event: &gap_body(n),
    }
    .run(&mut *tx)
    .await?;
    queries::close_raw_operation::Query { operation_id: id }
        .run(&mut *tx)
        .await?;
    tx.commit().await
}

async fn writer(
    path: &Path,
    id: &str,
    runtime: &str,
    mut rx: mpsc::Receiver<Row>,
    lost: &AtomicI64,
) -> sqlx::Result<()> {
    let mut db = connect_sqlite(path, Policy::Worker).await?;
    let mut next = 1;
    let mut ended = false;
    loop {
        let row = match timeout(Duration::from_millis(100), rx.recv()).await {
            Ok(Some(row)) => row,
            Err(_) if lost.load(Ordering::Acquire) != next => continue,
            Ok(None) | Err(_) => {
                if next > 1 && (!ended || lost.load(Ordering::Acquire) == next) {
                    gap(&mut db, id, next).await?;
                }
                return Ok(());
            }
        };
        let save = async {
            let mut tx = db.begin().await?;
            if next == 1 {
                // Refuse a second stream for a reused physical ID, including after restart.
                queries::insert_raw_operation::Query {
                    operation_id: id,
                    runtime,
                    closed: 0,
                }
                .run(&mut *tx)
                .await?;
            }
            queries::insert_raw_event::Query {
                operation_id: id,
                seq: row.n,
                event: &row.body,
            }
            .run(&mut *tx)
            .await?;
            if row.end {
                queries::close_raw_operation::Query { operation_id: id }
                    .run(&mut *tx)
                    .await?;
            }
            tx.commit().await
        };
        if save.await.is_err() {
            if next > 1 {
                let _ = gap(&mut db, id, next).await;
            }
            return Ok(());
        }
        next += 1;
        ended |= row.end;
    }
}
pub(crate) async fn page(
    db: &mut SqliteConnection,
    op: &str,
    after: i64,
) -> sqlx::Result<Option<Value>> {
    let Some(runtime) = (queries::raw_runtime::Query { operation_id: op })
        .run(&mut *db)
        .await?
    else {
        return Ok(None);
    };
    let mut events = queries::raw_events::Query {
        operation_id: op,
        after,
    }
    .run(db)
    .await?
    .into_iter()
    .map(|row| {
        serde_json::from_str::<Value>(&row.event)
            .map_err(|error| sqlx::Error::Decode(Box::new(error)))
    })
    .collect::<sqlx::Result<Vec<_>>>()?;
    let next = if events.len() > 32 {
        events.pop();
        events.last().and_then(|v| v["seq"].as_u64())
    } else {
        None
    };
    Ok(Some(
        json!({"operation_id":op,"runtime":runtime.runtime,"capture_status":"recorded","events":events,"next_after":next}),
    ))
}

#[cfg(test)]
mod bounds_tests {
    use super::*;

    fn lane(size: usize) -> (Trace, mpsc::Receiver<Row>) {
        let (tx, rx) = mpsc::channel(size);
        (
            Trace(Arc::new(Shared {
                overflow: None,
                root: PathBuf::from("/var/lib/sakti-test"),
                tx,
                seq: Mutex::default(),
                gap: Arc::default(),
            })),
            rx,
        )
    }
    fn emit(t: &Trace, p: &Value) {
        t.record(
            "codemode",
            "host_to_codemode",
            "tool_result",
            "fixture",
            None,
            None,
            p,
        );
    }

    #[test]
    fn previews_are_payloads_and_credentials_are_not_values_or_keys() {
        let root = Path::new("/var/lib/sakti-test");
        let v = json!({"ok":null,"access_token":"test-secret-material","nested":[{"apiKey":"test-secret-material"}],
                      "other":"Authorization: Bearer test-secret-material","host":"/var/lib/sakti-test/slot"});
        let (safe, red, cut) = sanitized(&v, root);
        assert!(red && !cut);
        assert!(!safe.to_string().contains("test-secret-material"));
        assert!(!preview(&v, root, false).contains("test-secret-material"));
        assert_eq!(preview(&Value::Null, root, false), "null");
        assert_eq!(preview(&json!("Completed"), root, false), "\"Completed\"");
        assert_eq!(
            text_preview("denied by operator", root),
            "denied by operator"
        );
        let large = json!("界".repeat(80_000));
        assert_eq!(sanitized(&large, root), (Value::Null, false, true));
        let small = preview(&large, root, false);
        assert!(small.contains('界') && small.ends_with(CUT) && small.len() <= PREVIEW);
    }

    #[test]
    fn chat_preview_keeps_project_paths_and_hides_private_values() {
        let root = Path::new("/home/example/.sakti");
        let content = "See /home/example/project/AGENTS.md and /Users/example/project/README.md.";
        let v = json!({
            "content": content,
            "home_config": "/home/example/.ssh/id_ed25519",
            "state_path": "/home/example/.sakti/state.sqlite",
            "credentials": "fixture credentials",
        });
        let rendered: Value = serde_json::from_str(&preview(&v, root, false)).unwrap();
        assert_eq!(rendered["content"], content);
        for key in ["home_config", "state_path", "credentials"] {
            assert_eq!(rendered[key], MARK, "{key}");
        }
        let (capture, redacted, truncated) = sanitized(&v, root);
        assert!(redacted && !truncated);
        assert_eq!(capture["content"], MARK);
    }

    #[test]
    fn parallel_observations_share_contiguous_order_and_one_gap() {
        let (t, mut rx) = lane(32);
        std::thread::scope(|scope| {
            for n in 0..4 {
                let t = t.clone();
                scope.spawn(move || {
                    for i in 0..16 {
                        emit(&t, &json!([n, i]));
                    }
                });
            }
        });
        let mut ns = Vec::new();
        while let Ok(row) = rx.try_recv() {
            ns.push(row.n);
        }
        assert_eq!(ns, (1..=32).collect::<Vec<_>>());
        assert_eq!(t.0.gap.load(Ordering::Acquire), 33);
        emit(&t, &json!(1));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn byte_and_sequence_limits_reserve_a_single_loss_marker() {
        let (t, mut rx) = lane(2);
        let body = json!("x".repeat(PAYLOAD - 2));
        for _ in 0..100 {
            emit(&t, &body);
            let _ = rx.try_recv();
        }
        let n = t.0.gap.load(Ordering::Acquire);
        assert!(n > 1 && n < 100 && t.0.seq.lock().unwrap().bytes <= OP_BYTES - 512);
        let (t, mut rx) = lane(1);
        for _ in 0..MAX_SEQ + 2 {
            emit(&t, &Value::Null);
            let _ = rx.try_recv();
        }
        assert_eq!(t.0.gap.load(Ordering::Acquire), MAX_SEQ);
    }

    #[tokio::test]
    async fn restart_adds_one_gap_and_pages_do_not_mix_operations() {
        let mut c = SqliteConnection::connect(":memory:").await.unwrap();
        let a = uuid::Uuid::new_v4().to_string();
        let b = uuid::Uuid::new_v4().to_string();
        let ddl = include_str!("../../../tests/fixtures/schema/conversation-context.sql");
        sqlx::raw_sql(ddl).execute(&mut c).await.unwrap();
        for op in [&a, &b] {
            queries::insert_raw_operation::Query {
                operation_id: op,
                runtime: "pi",
                closed: 0,
            }
            .run(&mut c)
            .await
            .unwrap();
            for n in 1..=35 {
                queries::insert_raw_event::Query {
                    operation_id: op,
                    seq: n,
                    event: &json!({"seq":n,"payload":op}).to_string(),
                }
                .run(&mut c)
                .await
                .unwrap();
            }
        }
        let mut tx = c.begin().await.unwrap();
        sqlx::raw_sql(ddl).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        sqlx::raw_sql(ddl).execute(&mut c).await.unwrap();
        let p = page(&mut c, &a, 0).await.unwrap().unwrap();
        assert_eq!(p["next_after"], 32);
        assert_eq!(p["events"].as_array().unwrap().len(), 32);
        let p = page(&mut c, &a, 32).await.unwrap().unwrap();
        let events = p["events"].as_array().unwrap();
        assert_eq!(events.len(), 4);
        assert!(events[..3].iter().all(|e| e["payload"] == a));
        assert_eq!(events[3]["kind"], "capture_gap");
        assert!(p["next_after"].is_null());
        assert!(page(&mut c, "unknown", 0).await.unwrap().is_none());
    }
}
