//! Private per-invocation copy of the pinned Vibe Plan transcript.
use super::super::super::{disk, installation::Active, registry::Record};
use super::read_profile;
use crate::plan::native::{Checkpoint, VibeSession};
use sakti_protocol::AgentSelection;
use sakti_runtime_contract::RunErrorCode as E;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
};
use tokio::process::Command;
use uuid::Uuid;

const SNAPSHOT_LIMIT: u64 = 8 * 1024 * 1024;
const MAX_FILES: usize = 256;

pub(in super::super::super) struct Guard {
    home: PathBuf,
    sessions: PathBuf,
}

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.home);
    }
}

pub(in super::super::super) fn prepare(
    command: &mut Command,
    root: &Path,
    record: &Record,
    exe: &Path,
) -> Result<Option<Guard>, E> {
    let base = root.join("harnesses/mistral-vibe");
    if record.key() != "mistral-vibe"
        || record.version != "3.2.1"
        || disk::read::<Active>(&base.join("active.json"), 16384)
            .ok()
            .and_then(|active| active.checked(&base, record))
            .as_deref()
            != Some(exe)
    {
        return Ok(None);
    }
    let profile = root.join("vibe-home");
    // File-backed logins belong to the existing profile and may rotate there.
    for name in [".env", "oidc_tokens.json"] {
        match profile.join(name).symlink_metadata() {
            Ok(_) => return Ok(None),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(E::AuthRequired),
        }
    }
    let mut config = read(&profile.join("config.toml"), 1024 * 1024)?
        .parse::<toml_edit::DocumentMut>()
        .map_err(|_| E::UnsupportedConfiguration)?;
    // The account RPC identifies the Mistral login. Custom providers can
    // choose credentials independently of that login.
    if config
        .get("providers")
        .is_some_and(|providers| !providers.as_array().is_some_and(toml_edit::Array::is_empty))
    {
        return Ok(None);
    }
    // Keep the temporary VIBE_HOME beside vibe-home so Vibe's project
    // configuration search stops at the same Host data boundary.
    let home = root.join(format!("vibe-plan-{}", Uuid::new_v4()));
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&home)
        .map_err(|_| E::Unavailable)?;
    let guard = Guard {
        sessions: home.join("sessions"),
        home,
    };
    config["session_logging"] = toml_edit::Item::Table(toml_edit::Table::new());
    config["session_logging"]["save_dir"] =
        toml_edit::value(guard.sessions.to_str().ok_or(E::UnsupportedConfiguration)?);
    config["session_logging"]["generate_titles"] = toml_edit::value(false);
    disk::write(
        &guard.home.join("config.toml"),
        config.to_string().as_bytes(),
    )
    .map_err(|_| E::Unavailable)?;
    if let Some(mechanism) = read_profile(&profile.join("auth_mechanism.json"), 4096)? {
        disk::write(
            &guard.home.join("auth_mechanism.json"),
            mechanism.as_bytes(),
        )
        .map_err(|_| E::Unavailable)?;
    }
    super::seed_model_catalog(&profile, &guard.home);
    command.env("VIBE_HOME", &guard.home);
    Ok(Some(guard))
}

pub(in super::super::super) fn identity(response: &Value, domain: &Value) -> Result<String, E> {
    let id = |value: &Value| {
        value
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control))
            .map(str::to_owned)
    };
    let account = id(&response["id"]).ok_or(E::AuthRequired)?;
    let entity = |name: &str| match &response[name] {
        Value::Null => Ok(None),
        value => id(&value["id"]).map(Some).ok_or(E::AuthRequired),
    };
    let bytes = serde_json::to_vec(&json!([
        "sakti.vibe.plan.identity.v1",
        account,
        entity("organization")?,
        entity("workspace")?,
        domain,
    ]))
    .map_err(|_| E::Protocol)?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

impl Guard {
    pub(in super::super::super) fn restore(&self, cwd: &Path, saved: &Checkpoint) -> Result<(), E> {
        let state = saved.vibe_session.as_ref().ok_or(E::Protocol)?;
        let directory = self.session_directory(&saved.session_id)?;
        validate(&state.files, cwd, &saved.session_id)?;
        for (name, body) in &state.files {
            disk::write(&directory.join(name), body.as_bytes()).map_err(|_| E::Unavailable)?;
        }
        Ok(())
    }

    pub(in super::super::super) fn checkpoint(
        &self,
        cwd: &Path,
        session_id: &str,
        selection: AgentSelection,
        profile: String,
    ) -> Result<Checkpoint, E> {
        let directory = self.session_directory(session_id)?;
        let files = snapshot(&self.sessions, &directory, cwd, session_id)?;
        Ok(Checkpoint {
            selection,
            session_id: session_id.to_owned(),
            profile,
            binding_salt: String::new(),
            runtime: None,
            history: String::new(),
            vibe_session: Some(VibeSession { files }),
        })
    }

    fn session_directory(&self, id: &str) -> Result<PathBuf, E> {
        if !Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id) {
            return Err(E::Protocol);
        }
        Ok(self.sessions.join("unified").join(id))
    }
}

pub(in super::super::super) fn worker_session(store: &Path, cwd: &Path, id: &str) -> bool {
    if !Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id) {
        return false;
    }
    worker_inventory(store, Some(id))
        && snapshot(store, &store.join("unified").join(id), cwd, id).is_ok()
}

pub(in super::super::super) fn worker_inventory(store: &Path, expected: Option<&str>) -> bool {
    let unified = store.join("unified");
    match unified.symlink_metadata() {
        Ok(meta) if meta.is_dir() => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return expected.is_none(),
        _ => return false,
    }
    let Ok(entries) = fs::read_dir(unified) else {
        return false;
    };
    let mut found = false;
    for entry in entries {
        let Ok(entry) = entry else { return false };
        let name = entry.file_name();
        if name.to_str() == expected
            && expected.is_some()
            && entry.file_type().is_ok_and(|kind| kind.is_dir())
        {
            found = true;
            continue;
        }
        // Vibe's flat store also writes empty shard locks beside sessions.
        let lock = name
            .to_str()
            .and_then(|name| name.strip_prefix(".vibe-meta-"))
            .and_then(|suffix| suffix.strip_suffix(".lock"))
            .is_some_and(|shard| shard.len() == 2 && shard.bytes().all(|b| b.is_ascii_hexdigit()));
        if !lock
            || !entry.path().symlink_metadata().is_ok_and(|meta| {
                meta.is_file()
                    && meta.len() == 0
                    && meta.nlink() == 1
                    && meta.uid() == unsafe { libc::geteuid() }
                    && meta.mode() & 0o777 == 0o600
            })
        {
            return false;
        }
    }
    found == expected.is_some()
}

fn snapshot(
    sessions: &Path,
    directory: &Path,
    cwd: &Path,
    session_id: &str,
) -> Result<BTreeMap<String, String>, E> {
    let mut files = BTreeMap::new();
    let mut remaining = SNAPSHOT_LIMIT;
    let mut take = |name: &str| {
        if files.len() >= MAX_FILES
            || !allowed_file(name)
            || !directory.join(name).parent().is_some_and(|parent| {
                parent
                    .ancestors()
                    .take_while(|path| *path != sessions)
                    .all(|path| path.symlink_metadata().is_ok_and(|meta| meta.is_dir()))
            })
        {
            return Err(E::Protocol);
        }
        let content = read(&directory.join(name), remaining)?;
        remaining -= content.len() as u64;
        files.insert(name.to_owned(), content.clone());
        Ok(content)
    };
    let current: Value = serde_json::from_str(&take("CURRENT")?).map_err(|_| E::Protocol)?;
    let generation = generation_prefix(&current)?;
    let manifest: Value = serde_json::from_str(&take(&format!("{generation}/manifest.json"))?)
        .map_err(|_| E::Protocol)?;
    for kind in ["checkpoint", "projection_state", "runtime_state"] {
        let descriptor = &manifest[kind];
        let record = descriptor["path"].as_str().ok_or(E::Protocol)?;
        take(&format!("{generation}/{record}"))?;
        if let Some(chunks) = descriptor["chunks"].as_array() {
            for chunk in chunks {
                let digest = chunk.as_str().ok_or(E::Protocol)?;
                take(&format!("chunks/{digest}.json"))?;
            }
        }
    }
    take(
        manifest["recovery_journal_segment"]["path"]
            .as_str()
            .ok_or(E::Protocol)?,
    )?;
    validate(&files, cwd, session_id)?;
    Ok(files)
}

fn read(path: &Path, limit: u64) -> Result<String, E> {
    read_profile(path, limit)?.ok_or(E::Protocol)
}

fn slug(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
}

fn allowed_file(name: &str) -> bool {
    let parts: Vec<_> = name.split('/').collect();
    match parts.as_slice() {
        ["CURRENT"] => true,
        ["journal", file] => file.strip_suffix(".jsonl").is_some_and(slug),
        ["chunks", file] => file.strip_suffix(".json").is_some_and(slug),
        ["generations", generation, file] => {
            slug(generation)
                && matches!(
                    *file,
                    "checkpoint.json"
                        | "manifest.json"
                        | "projection-state.json"
                        | "runtime-state.json"
                )
        }
        _ => false,
    }
}

fn generation_prefix(current: &Value) -> Result<String, E> {
    let generation = current["generation"]
        .as_str()
        .filter(|id| id.len() == 16 && id.bytes().all(|byte| byte.is_ascii_digit()))
        .ok_or(E::Protocol)?;
    Ok(format!("generations/{generation}"))
}

fn validate(files: &BTreeMap<String, String>, cwd: &Path, session_id: &str) -> Result<(), E> {
    if files.len() > MAX_FILES
        || files.keys().any(|name| !allowed_file(name))
        || files.values().map(|body| body.len() as u64).sum::<u64>() > SNAPSHOT_LIMIT
    {
        return Err(E::Protocol);
    }
    let document = |name: &str| -> Result<Value, E> {
        serde_json::from_str(files.get(name).ok_or(E::Protocol)?).map_err(|_| E::Protocol)
    };
    let current = document("CURRENT")?;
    if current["session_id"] != session_id
        || current["store_format"] != "mistral.vibe.unified-session-store/v1"
    {
        return Err(E::Protocol);
    }
    let generation = generation_prefix(&current)?;
    let manifest = document(&format!("{generation}/manifest.json"))?;
    let runtime = document(&format!("{generation}/runtime-state.json"))?;
    let metadata = &runtime["session_metadata"];
    if manifest["session_id"] != session_id
        || manifest["execution_state"] != "quiescent"
        || runtime["session_id"] != session_id
        || metadata["cwd"].as_str() != cwd.to_str()
        || metadata["root_session_id"] != session_id
        || !metadata["parent_session_id"].is_null()
    {
        return Err(E::Protocol);
    }
    Ok(())
}
