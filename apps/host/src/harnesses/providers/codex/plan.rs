use super::{E, Login, Record, disk, roles};
use crate::plan::native::{Checkpoint, NativePlan};
use sakti_protocol::AgentSelection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Component, Path, PathBuf},
};
use uuid::Uuid;

const LIMIT: usize = 8 * 1024 * 1024;

#[derive(Deserialize, Serialize)]
struct Rollout {
    path: PathBuf,
    text: String,
}

impl Rollout {
    fn valid(&self, cwd: &Path, id: &str) -> bool {
        let components = self.path.components().collect::<Vec<_>>();
        let [
            Component::Normal(sessions),
            Component::Normal(year),
            Component::Normal(month),
            Component::Normal(day),
            Component::Normal(file),
        ] = components.as_slice()
        else {
            return false;
        };
        let stamp = |value: &std::ffi::OsStr, length| {
            value
                .to_str()
                .is_some_and(|s| s.len() == length && s.bytes().all(|b| b.is_ascii_digit()))
        };
        if sessions != &"sessions"
            || !stamp(year, 4)
            || !stamp(month, 2)
            || !stamp(day, 2)
            || !file
                .to_str()
                .is_some_and(|s| s.starts_with("rollout-") && s.ends_with(&format!("-{id}.jsonl")))
            || !Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id)
            || self.text.len() > LIMIT
            || !self.text.ends_with('\n')
        {
            return false;
        }
        let Some(header) = self
            .text
            .lines()
            .next()
            .and_then(|line| serde_json::from_str::<Value>(line).ok())
        else {
            return false;
        };
        header["type"] == "session_meta"
            && header["payload"]["id"] == id
            && header["payload"]["cwd"].as_str() == cwd.to_str()
            && header["payload"]["forked_from_id"].is_null()
    }
}

pub(super) struct Binding<'a> {
    plan: &'a NativePlan,
    selection: &'a AgentSelection,
    runtime: String,
    profile: String,
}

impl<'a> Binding<'a> {
    pub(super) fn new(
        plan: &'a NativePlan,
        selection: &'a AgentSelection,
        record: &Record,
        executable: &Path,
        login: &Login,
    ) -> Result<Self, E> {
        let runtime = roles::runtime(record, &[executable])?;
        let policy = Sha256::digest(b"sakti.codex.plan.read-only.v1");
        let profile = format!("{:x}", Sha256::digest(login.bind(policy.into())));
        Ok(Self {
            plan,
            selection,
            runtime,
            profile,
        })
    }

    pub(super) fn restore(&self, home: &Path, cwd: &Path) -> Result<Option<&str>, E> {
        let Some(saved) = &self.plan.previous else {
            return Ok(None);
        };
        if saved.selection != *self.selection
            || saved.runtime.as_ref() != Some(&self.runtime)
            || saved.profile != self.profile
            || saved.binding_salt != "codex-plan-v1"
        {
            return Err(E::PolicyUnsupported);
        }
        if saved.history.len() > LIMIT * 2 {
            return Err(E::ReplyTooLarge);
        }
        let rollout: Rollout = serde_json::from_str(&saved.history).map_err(|_| E::Protocol)?;
        if !rollout.valid(cwd, &saved.session_id) {
            return Err(E::PolicyUnsupported);
        }
        disk::write(&home.join(rollout.path), rollout.text.as_bytes())
            .map_err(|_| E::Unavailable)?;
        Ok(Some(&saved.session_id))
    }

    pub(super) fn save(
        &self,
        home: &Path,
        cwd: &Path,
        id: &str,
        path: &Path,
        selected_model: &str,
    ) -> Result<(), E> {
        let relative = path.strip_prefix(home).map_err(|_| E::PolicyUnsupported)?;
        if path.canonicalize().ok().as_deref() != Some(path) {
            return Err(E::PolicyUnsupported);
        }
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .map_err(|_| E::Protocol)?;
        if !file
            .metadata()
            .is_ok_and(|meta| meta.is_file() && meta.len() <= LIMIT as u64)
        {
            return Err(E::PolicyUnsupported);
        }
        let mut text = String::new();
        file.take(LIMIT as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|_| E::Protocol)?;
        let rollout = Rollout {
            path: relative.to_owned(),
            text,
        };
        if !rollout.valid(cwd, id) || fs::symlink_metadata(path).is_err() {
            return Err(E::PolicyUnsupported);
        }
        let mut selection = self.selection.clone();
        selection.configuration.model = Some(selected_model.to_owned());
        self.plan
            .completed
            .set(Checkpoint {
                selection,
                session_id: id.to_owned(),
                profile: self.profile.clone(),
                binding_salt: "codex-plan-v1".into(),
                runtime: Some(self.runtime.clone()),
                effective_model: None,
                history: serde_json::to_string(&rollout).map_err(|_| E::Protocol)?,
                vibe_session: None,
            })
            .map_err(|_| E::Protocol)
    }
}
