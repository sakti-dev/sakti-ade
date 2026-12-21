//! Worker-only witness construction. Nothing here enrolls an adapter.
//! Negative evidence is intentionally narrower than "the parser failed".
use super::{PermissionMode, Verified, WorkerRun, git, matches_store, restricted};
use sakti_runtime_contract::RunErrorCode as E;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use tokio::process::Command;

// Tree::managed reserves a fresh immutable marker before spawning a scoped
// child, and rejects an existing marker even in fallback mode. Refuse exec
// without that reservation. This is NOT proof of membership: the normal
// admission gate still runs next, and the live Tree is checked at each fence.
pub(crate) fn require_scope(cmd: &mut Command, run: &WorkerRun) -> Result<(), E> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let marker = run
        .data_root
        .join("acp-scopes")
        .join(format!("worker-{}.launch", run.operation_id));
    let path = CString::new(marker.as_os_str().as_bytes()).map_err(|_| E::PolicyUnsupported)?;
    // SAFETY: the owned C string lives in the closure. Only async-signal-safe
    // metadata inspection and stack values are used between fork and exec.
    unsafe {
        cmd.pre_exec(move || {
            // Session data created by providers must stay owner-only.
            libc::umask(0o077);
            let mut stat: libc::stat = std::mem::zeroed();
            if libc::lstat(path.as_ptr(), &mut stat) != 0
                || stat.st_mode & libc::S_IFMT != libc::S_IFREG
                || stat.st_mode & 0o077 != 0
                || stat.st_nlink != 1
                || stat.st_uid != libc::geteuid()
            {
                return Err(std::io::Error::from_raw_os_error(libc::ECANCELED));
            }
            Ok(())
        });
    }
    Ok(())
}

// Value's usual last-key-wins semantics are unsafe for permission choices,
// session identity and mode evidence. Reject ambiguous fields at every depth.
pub(crate) struct Unique(pub(crate) Value);

impl<'de> serde::Deserialize<'de> for Unique {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::{Error, MapAccess, SeqAccess, Visitor};
        struct Strict;
        impl<'input> Visitor<'input> for Strict {
            type Value = Unique;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("unambiguous JSON")
            }
            fn visit_unit<A>(self) -> Result<Unique, A> {
                Ok(Unique(Value::Null))
            }
            fn visit_bool<A>(self, b: bool) -> Result<Unique, A> {
                Ok(Unique(b.into()))
            }
            fn visit_i64<A>(self, n: i64) -> Result<Unique, A> {
                Ok(Unique(n.into()))
            }
            fn visit_u64<A>(self, n: u64) -> Result<Unique, A> {
                Ok(Unique(n.into()))
            }
            fn visit_f64<A: Error>(self, n: f64) -> Result<Unique, A> {
                serde_json::Number::from_f64(n)
                    .map(|v| Unique(v.into()))
                    .ok_or_else(|| A::custom("invalid number"))
            }
            fn visit_str<A>(self, s: &str) -> Result<Unique, A> {
                Ok(Unique(s.into()))
            }
            fn visit_seq<A: SeqAccess<'input>>(self, mut a: A) -> Result<Unique, A::Error> {
                let mut items = vec![];
                while let Some(Unique(v)) = a.next_element()? {
                    items.push(v);
                }
                Ok(Unique(Value::Array(items)))
            }
            fn visit_map<A: MapAccess<'input>>(self, mut a: A) -> Result<Unique, A::Error> {
                let mut fields = serde_json::Map::new();
                while let Some((k, Unique(v))) = a.next_entry::<String, Unique>()? {
                    if fields.insert(k, v).is_some() {
                        return Err(A::Error::custom("duplicate field"));
                    }
                }
                Ok(Unique(Value::Object(fields)))
            }
        }
        d.deserialize_any(Strict)
    }
}

// Require a fixed selection; an implicit "default" can change after restart.
// The caller supplies *observed* values after checking the provider's mode,
// tool surface, sandbox and catalog. A different effective value cannot hash
// to the admission ticket just by echoing the original selection.
pub(crate) fn policy(run: &WorkerRun, model: &str, level: Option<&str>) -> Option<[u8; 32]> {
    let config = &run.selection.configuration;
    let full = run.permission_mode == PermissionMode::FullAccess;
    let (key, boundary) = match config.agent_id.as_str() {
        "codex" if full => ("reasoning_effort", "openai:never:user:dangerFullAccess"),
        "antigravity" if full => ("thought_level", "gemini:default:host-allow-once"),
        "mistral-vibe" if full => ("thinking", "mistral:auto-approve:no-mcp"),
        "pi" if full => ("thought_level", "read,bash,edit,write:no-extensions"),
        "pi" => ("thought_level", "read,bash,edit,write:fresh-host-bridge"),
        _ => return None,
    };
    let level = level?;
    if model.is_empty()
        || level.is_empty()
        || config.model.as_deref() != Some(model)
        || config.options.len() != 1
        || config.options.get(key).map(String::as_str) != Some(level)
    {
        return None;
    }
    let data = serde_json::to_vec(&(
        "sakti.worker.effective.v1",
        &config.agent_id,
        model,
        key,
        level,
        run.permission_mode,
        boundary,
    ))
    .ok()?;
    Some(Sha256::digest(data).into())
}

pub(crate) fn bridge_context(run: &WorkerRun) -> Option<String> {
    restricted::context(run, &git::stamp(&run.cwd).ok()?)
}

pub(crate) fn pi_codemode_policy(run: &WorkerRun, model: &str, level: &str) -> Option<[u8; 32]> {
    codemode_policy(run, "pi", "thought_level", model, level)
}

pub(crate) fn codemode_policy(
    run: &WorkerRun,
    provider: &str,
    option: &str,
    model: &str,
    level: &str,
) -> Option<[u8; 32]> {
    let config = &run.selection.configuration;
    if config.agent_id != provider
        || run.permission_mode != PermissionMode::FullAccess
        || config.model.as_deref() != Some(model)
        || config.options.len() != 1
        || config.options.get(option).map(String::as_str) != Some(level)
    {
        return None;
    }
    let data = if provider == "pi" {
        serde_json::to_vec(&("sakti.pi.worker.codemode.v1", model, level))
    } else {
        serde_json::to_vec(&("sakti.worker.codemode.v1", provider, option, model, level))
    }
    .ok()?;
    Some(Sha256::digest(data).into())
}

type Generation = (u64, u64, i64, i64);

fn generation(m: &fs::Metadata) -> Generation {
    (m.dev(), m.ino(), m.ctime(), m.ctime_nsec())
}

// Use only the dedicated, atomically replaced Worker slot. Never hash the
// secret or read a CLI login. This binds a local credential generation, NOT
// a remote principal: providers without that proof must remain unenrolled.
pub(crate) fn verified(run: &WorkerRun, package: Value, slot: &Path) -> Option<Verified> {
    git::exact(slot).ok()?;
    let m = slot.symlink_metadata().ok()?;
    if !private_file(&m) || !(1..=16384).contains(&m.len()) {
        return None;
    }
    let config = &run.selection.configuration;
    let identity = serde_json::to_vec(&(
        "sakti.worker.install.v1",
        &config.agent_id,
        package,
        slot,
        generation(&m),
    ))
    .ok()?;
    verified_identity(run, &identity)
}

pub(crate) fn verified_identity(run: &WorkerRun, identity: &[u8]) -> Option<Verified> {
    let config = &run.selection.configuration;
    Some(Verified {
        install: Sha256::digest(identity).into(),
        requires_principal: false,
        first_session_pending: false,
        policy: policy(
            run,
            config.model.as_deref()?,
            config.options.values().next().map(String::as_str),
        )?,
        session,
        missing,
    })
}

fn private_file(m: &fs::Metadata) -> bool {
    m.is_file()
        && m.mode() & 0o7777 == 0o600
        && m.nlink() == 1
        && m.uid() == unsafe { libc::geteuid() }
}

fn entries(dir: &Path, limit: usize) -> Option<Vec<PathBuf>> {
    if !super::private(dir) {
        return None;
    }
    let mut files = Vec::new();
    for child in fs::read_dir(dir).ok()? {
        if files.len() >= limit {
            return None;
        }
        files.push(child.ok()?.path());
    }
    files.sort_unstable();
    Some(files)
}

fn only(dir: &Path) -> Option<PathBuf> {
    entries(dir, 1)?.pop()
}

fn read(path: &Path, cap: u64) -> Option<Vec<u8>> {
    git::exact(path).ok()?;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
        .ok()?;
    let m = file.metadata().ok()?;
    if !private_file(&m) || m.len() > cap {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(cap + 1).read_to_end(&mut bytes).ok()?;
    let after = path.symlink_metadata().ok()?;
    (bytes.len() as u64 == m.len() && generation(&m) == generation(&after)).then_some(bytes)
}

fn jsonl(bytes: &[u8], mut inspect: impl FnMut(usize, &Value) -> bool) -> Option<()> {
    if bytes.is_empty() {
        return Some(());
    }
    for (index, row) in bytes
        .strip_suffix(b"\n")?
        .split(|b| *b == b'\n')
        .enumerate()
    {
        if row.len() > 1024 * 1024 || index >= 16384 {
            return None;
        }
        let Unique(value) = serde_json::from_slice(row).ok()?;
        if !value.is_object() || !inspect(index, &value) {
            return None;
        }
    }
    Some(())
}

const LIMIT: u64 = 8 * 1024 * 1024;

fn canonical_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok_and(|v| !v.is_nil() && v.to_string() == id)
}

fn rollout(dir: &Path, cwd: &Path, id: &str) -> Option<PathBuf> {
    let mut path = dir.to_owned();
    for width in [4, 2, 2] {
        path = only(&path)?;
        let part = path.file_name()?.to_str()?;
        if part.len() != width || !part.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
    }
    let file = only(&path)?;
    let name = file.file_name()?.to_str()?;
    if !name.starts_with("rollout-") || !name.ends_with(&format!("-{id}.jsonl")) {
        return None;
    }
    let bytes = read(&file, LIMIT)?;
    if bytes.is_empty() {
        return None;
    }
    jsonl(&bytes, |index, line| {
        let payload = &line["payload"];
        if index == 0 {
            return line["type"] == "session_meta"
                && payload["id"] == id
                && payload["cwd"] == json!(cwd)
                && payload["model_provider"] == "openai"
                && payload["forked_from_id"].is_null();
        }
        // Only the first record binds the session. Additive body variants
        // cannot establish progress or history. A conflicting identity,
        // fork or cwd is corruption even inside a future record type.
        line["type"]
            .as_str()
            .is_some_and(|kind| !kind.is_empty() && kind.len() <= 256 && kind != "session_meta")
            && payload.is_object()
            && payload["forked_from_id"].is_null()
            && payload.get("session_id").is_none_or(|v| v == id)
            && payload.get("thread_id").is_none_or(|v| v == id)
            && payload.get("model_provider").is_none_or(|v| v == "openai")
            && (line["type"] != "turn_context" && payload.get("cwd").is_none()
                || payload["cwd"] == json!(cwd))
    })?;
    Some(file)
}

pub(crate) fn codex_path(run: &WorkerRun, dir: &Path, home: &Path, id: &str, path: &Value) -> bool {
    let link = home.join(".codex/sessions");
    matches_store(run, dir)
        && canonical_id(id)
        && fs::read_link(&link).is_ok_and(|p| p.as_os_str() == dir.as_os_str())
        && rollout(dir, &run.cwd, id).is_some_and(|expected| {
            // Only our deliberately installed HOME link is an allowed alias.
            path == &json!(expected)
                || expected
                    .strip_prefix(dir)
                    .is_ok_and(|relative| path == &json!(link.join(relative)))
        })
}

pub(crate) fn codex_codemode_session(run: &WorkerRun, dir: &Path, id: &str) -> bool {
    let cwd = dir.join("cwd");
    matches_store(run, dir)
        && canonical_id(id)
        && entries(&cwd, 0).is_some()
        && rollout(&dir.join("sessions"), &cwd, id).is_some()
}

pub(crate) fn codex_codemode_missing(run: &WorkerRun, dir: &Path, id: &str) -> bool {
    matches_store(run, dir)
        && canonical_id(id)
        && entries(&dir.join("cwd"), 0).is_some()
        && entries(&dir.join("sessions"), 0).is_some()
}

pub(crate) fn codex_codemode_results(run: &WorkerRun, dir: &Path, id: &str) -> Option<u64> {
    if !codex_codemode_session(run, dir, id) {
        return None;
    }
    let file = rollout(&dir.join("sessions"), &dir.join("cwd"), id)?;
    let bytes = read(&file, LIMIT)?;
    let mut offered = false;
    let mut pending = std::collections::BTreeSet::new();
    let mut completed = std::collections::BTreeSet::new();
    jsonl(&bytes, |_, entry| {
        if entry["type"] != "response_item" {
            return true;
        }
        let item = &entry["payload"];
        match item["type"].as_str() {
            Some("message") => {
                offered |= item["role"] == "user";
                true
            }
            Some("function_call") => {
                (item["name"] == "mcp__sakti__sakti_codemode"
                    || (item["namespace"] == "mcp__sakti" && item["name"] == "sakti_codemode"))
                    && item["call_id"].as_str().is_some_and(|id| {
                        super::token(id) && !completed.contains(id) && pending.insert(id.to_owned())
                    })
            }
            Some("function_call_output") => item["call_id"]
                .as_str()
                .is_some_and(|id| pending.remove(id) && completed.insert(id.to_owned())),
            Some("reasoning") => true,
            Some("additional_tools") => item["role"] == "developer" && item["tools"].is_array(),
            _ => false,
        }
    })?;
    (offered && pending.is_empty()).then_some(completed.len() as u64)
}

fn vibe(dir: &Path, cwd: &Path, id: &str) -> Option<()> {
    let files = entries(dir, 2)?;
    let path = match files.as_slice() {
        [path] => path,
        [index, path] if index == &dir.join(".session_index.json") => {
            // This derived index may accompany the transcript but can
            // neither establish identity nor point to another session.
            let Unique(cache) = serde_json::from_slice(&read(index, 65536)?).ok()?;
            let row = cache.get(path.file_name()?.to_str()?)?;
            if cache.as_object()?.len() != 1
                || row["session_id"] != id
                || row["cwd"] != json!(cwd)
                || !row["parent_session_id"].is_null()
                || !row["mtime_ns"].is_u64()
            {
                return None;
            }
            path
        }
        _ => return None,
    };
    // The 3.2.1 loader globs by the first eight characters. Neither that
    // short name nor the cache is enough; require the full ID in meta.json.
    let name = path.file_name()?.to_str()?;
    if !name.starts_with("session_")
        || !name.ends_with(&format!("_{}", id.get(..8)?))
        || entries(path, 2)? != [path.join("messages.jsonl"), path.join("meta.json")]
    {
        return None;
    }
    let Unique(meta) = serde_json::from_slice(&read(&path.join("meta.json"), 262144)?).ok()?;
    if meta["session_id"] != id
        || meta["environment"]["working_directory"] != json!(cwd)
        || (!meta["origin_directory"].is_null() && meta["origin_directory"] != json!(cwd))
        || !meta["parent_session_id"].is_null()
    {
        return None;
    }
    let mut count = 0;
    jsonl(&read(&path.join("messages.jsonl"), LIMIT)?, |_, m| {
        count += 1;
        matches!(
            m["role"].as_str(),
            Some("user" | "assistant" | "system" | "tool")
        )
    })?;
    (meta["total_messages"] == count).then_some(())
}

// ACP's opaque conversation payload is not independent identity evidence.
// Also require the pinned endpoint to enumerate just this ID and worktree;
// keep registration closed until its real storage format has been audited.
fn antigravity(dir: &Path, id: &str) -> Option<()> {
    let file = only(dir)?;
    if file.file_name()?.to_str()? != format!("{id}.pb") {
        return None;
    }
    (!read(&file, LIMIT)?.is_empty()).then_some(())
}

fn pi(file: &Path, cwd: &Path, id: &str) -> Option<usize> {
    let bytes = read(file, LIMIT)?;
    if bytes.is_empty() {
        return None;
    }
    let mut messages = 0;
    let mut previous = Value::Null;
    let mut seen = std::collections::BTreeSet::new();
    jsonl(&bytes, |index, entry| {
        if index == 0 {
            return entry["type"] == "session"
                && entry["version"] == 3
                && entry["id"] == id
                && entry["cwd"] == json!(cwd)
                && entry["parentSession"].is_null()
                && entry["timestamp"].is_string();
        }
        if entry.get("parentId") != Some(&previous)
            || !entry["id"].as_str().is_some_and(super::token)
            || !seen.insert(entry["id"].to_string())
        {
            return false;
        }
        previous = entry["id"].clone();
        match entry["type"].as_str() {
            Some("message") if entry["message"]["role"].is_string() => messages += 1,
            Some("model_change" | "thinking_level_change" | "session_info") => {}
            _ => return false,
        }
        true
    })?;
    Some(messages)
}

pub(crate) fn pi_messages(run: &WorkerRun, dir: &Path, id: &str) -> Option<usize> {
    if !matches_store(run, dir) || !canonical_id(id) {
        return None;
    }
    let file = only(dir)?;
    if file != dir.join("session") {
        return None;
    }
    pi(&file, &run.cwd, id)
}

pub(crate) fn pi_codemode_session(run: &WorkerRun, dir: &Path, id: &str) -> bool {
    let cwd = dir.join("cwd");
    let file = dir.join("session");
    matches_store(run, dir)
        && canonical_id(id)
        && entries(&cwd, 0).is_some()
        && entries(dir, 2).is_some_and(|paths| paths == [cwd.clone(), file.clone()])
        && pi(&file, &cwd, id).is_some()
}

pub(crate) fn pi_codemode_results(run: &WorkerRun, dir: &Path, id: &str) -> Option<u64> {
    if !pi_codemode_session(run, dir, id) {
        return None;
    }
    let bytes = read(&dir.join("session"), LIMIT)?;
    let mut offered = false;
    let mut pending = std::collections::BTreeSet::new();
    let mut completed = std::collections::BTreeSet::new();
    jsonl(&bytes, |_, entry| {
        if entry["type"] != "message" {
            return true;
        }
        let message = &entry["message"];
        match message["role"].as_str() {
            Some("system") => pending.is_empty(),
            Some("user") => {
                offered = true;
                pending.is_empty()
            }
            Some("assistant") => message["content"].as_array().is_some_and(|items| {
                items
                    .iter()
                    .filter(|item| item["type"] == "toolCall")
                    .all(|item| {
                        item["name"] == "sakti_codemode"
                            && item["id"].as_str().is_some_and(|id| {
                                super::token(id)
                                    && !completed.contains(id)
                                    && pending.insert(id.to_owned())
                            })
                    })
            }),
            Some("toolResult") => {
                message["toolName"] == "sakti_codemode"
                    && message["isError"] == false
                    && message["toolCallId"]
                        .as_str()
                        .is_some_and(|id| pending.remove(id) && completed.insert(id.to_owned()))
            }
            _ => false,
        }
    })?;
    (offered && pending.is_empty()).then_some(completed.len() as u64)
}

pub(crate) fn pi_codemode_missing(run: &WorkerRun, dir: &Path, id: &str) -> bool {
    canonical_id(id) && matches_store(run, dir) && vacant_pi_codemode_store(run, dir)
}

pub(super) fn vacant_pi_codemode_store(run: &WorkerRun, dir: &Path) -> bool {
    let cwd = dir.join("cwd");
    run.selection.configuration.agent_id == "pi"
        && entries(dir, 1).is_some_and(|paths| {
            paths.is_empty() || (paths == [cwd.clone()] && entries(&cwd, 0).is_some())
        })
}

pub(crate) fn session(run: &WorkerRun, dir: &Path, id: &str) -> bool {
    matches_store(run, dir)
        && canonical_id(id)
        && match run.selection.configuration.agent_id.as_str() {
            "codex" => rollout(dir, &run.cwd, id).is_some(),
            "antigravity" => antigravity(dir, id).is_some(),
            "mistral-vibe" => vibe(dir, &run.cwd, id).is_some(),
            "pi" => pi_messages(run, dir, id).is_some(),
            _ => false,
        }
}

pub(crate) fn empty(run: &WorkerRun, dir: &Path) -> bool {
    matches_store(run, dir) && entries(dir, 0).is_some()
}

pub(crate) fn missing(run: &WorkerRun, dir: &Path, id: &str) -> bool {
    canonical_id(id)
        && matches!(
            run.selection.configuration.agent_id.as_str(),
            "codex" | "antigravity" | "mistral-vibe" | "pi"
        )
        && empty(run, dir)
}
