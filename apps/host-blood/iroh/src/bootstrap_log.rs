//! Structured Host diagnostics for the standalone packaged process.
//!
//! The Rust Host emits one JSON record per event to stderr and appends the same
//! records to `~/.sakti/logs/host.ndjson`. This module follows that contract for
//! the packaged Blood Host: the record keeps the Rust `fields.event` shape and
//! also exposes the top-level `event` field used by the Iroh startup line.

use std::{
    fs::{DirBuilder, File, OpenOptions},
    io::{self, Write},
    path::Path,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::{Map, Value};

static ENABLED: AtomicBool = AtomicBool::new(false);
static SINK: OnceLock<Mutex<Option<File>>> = OnceLock::new();

/// Opens the production append-only log with the Rust Host's private modes.
pub(crate) fn open_log(path: &Path) -> io::Result<File> {
    let mut directory = DirBuilder::new();
    directory.recursive(true);
    let mut file = OpenOptions::new();
    file.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        directory.mode(0o700);
        file.mode(0o600);
    }
    let parent = path.parent().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "Host log path has no parent")
    })?;
    directory.create(parent)?;
    file.open(path)
}

/// Enables diagnostics. Passing `None` keeps the output on stderr only.
pub(crate) fn initialize(file: Option<File>) {
    let _ = SINK.get_or_init(|| Mutex::new(file));
    ENABLED.store(true, Ordering::Release);
}

/// Enables stderr diagnostics when startup failed before opening the log.
pub(crate) fn ensure_initialized() {
    let _ = SINK.get_or_init(|| Mutex::new(None));
    ENABLED.store(true, Ordering::Release);
}

pub(crate) fn event(event: &str, fields: Vec<(&str, Value)>) {
    record("INFO", event, fields);
}

pub(crate) fn error(event: &str, fields: Vec<(&str, Value)>) {
    record("ERROR", event, fields);
}

fn record(level: &str, event: &str, fields: Vec<(&str, Value)>) {
    if !ENABLED.load(Ordering::Acquire) {
        return;
    }
    let line = event_line(level, event, fields);
    let mut stderr = io::stderr().lock();
    let _ = stderr.write_all(&line);
    let _ = stderr.flush();
    if let Some(sink) = SINK.get()
        && let Ok(mut guard) = sink.lock()
        && let Some(file) = guard.as_mut()
    {
        let _ = file.write_all(&line);
        let _ = file.flush();
    }
}

fn event_line(level: &str, event: &str, fields: Vec<(&str, Value)>) -> Vec<u8> {
    let mut object = Map::new();
    object.insert("timestamp".into(), Value::String(timestamp()));
    object.insert("level".into(), Value::String(level.into()));
    object.insert("target".into(), Value::String("sakti_host_blood".into()));
    object.insert("event".into(), Value::String(event.into()));
    let mut nested = Map::new();
    nested.insert("event".into(), Value::String(event.into()));
    for (key, value) in fields {
        object.insert(key.into(), value.clone());
        nested.insert(key.into(), value);
    }
    object.insert("fields".into(), Value::Object(nested));
    let mut line = serde_json::to_vec(&Value::Object(object))
        .unwrap_or_else(|_| format!("{{\"event\":\"{event}\"}}").into_bytes());
    line.push(b'\n');

    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifecycle_records_are_ndjson_with_the_rust_event_field() {
        for (level, event) in [
            ("INFO", "host_started"),
            ("INFO", "host_migration_applied"),
            ("INFO", "host_shutdown_requested"),
            ("INFO", "host_stopped"),
            ("ERROR", "host_failed"),
        ] {
            let line = event_line(
                level,
                event,
                vec![("detail", Value::from("fixture\nvalue"))],
            );
            assert_eq!(line.last(), Some(&b'\n'));
            assert!(!line[..line.len() - 1].contains(&b'\n'));
            let json: Value = serde_json::from_slice(&line).unwrap();
            assert_eq!(json["level"], level);
            assert_eq!(json["fields"]["event"], event);
            assert_eq!(json["fields"]["detail"], "fixture\nvalue");
        }
    }
}

fn timestamp() -> String {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let seconds = duration.as_secs() as i64;
    let millis = duration.subsec_millis();
    let days = seconds.div_euclid(86_400);
    let day_seconds = seconds.rem_euclid(86_400);
    let hour = day_seconds / 3_600;
    let minute = (day_seconds % 3_600) / 60;
    let second = day_seconds % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}
