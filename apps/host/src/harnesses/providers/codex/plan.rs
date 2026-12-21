use super::{E, Login, Record, disk, roles};
use crate::plan::native::{Checkpoint, InstructionDelivery, NativePlan};
use crate::worker_execution::native_resume::evidence::Unique;
use sakti_protocol::AgentSelection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
};
use uuid::Uuid;

const LIMIT: usize = 8 * 1024 * 1024;

#[derive(Deserialize, Serialize)]
struct Rollout {
    path: PathBuf,
    text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    latest_completed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    effective_effort: Option<String>,
}

pub(super) struct Restored<'a> {
    pub id: &'a str,
    pub latest_completed: Option<String>,
    pub effective_effort: Option<String>,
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
    fn valid_continuity(&self, cwd: &Path, id: &str) -> bool {
        // Validate the entire bounded saved record, not merely its path/header. Tool arguments
        // are retained by the provider and never interpreted as new Host actions.
        let mut lines = self.text.lines();
        let Ok(Unique(meta)) = serde_json::from_str(lines.next().unwrap_or("")) else {
            return false;
        };
        if meta["type"] != "session_meta"
            || meta["payload"]["id"] != id
            || meta["payload"]["model_provider"] != "openai"
            || !meta["payload"]["forked_from_id"].is_null()
            || meta["payload"]["cwd"].as_str() != cwd.to_str()
        {
            return false;
        }
        let mut count = 0;
        for line in lines {
            let Ok(Unique(row)) = serde_json::from_str(line) else {
                return false;
            };
            let payload = &row["payload"];
            if !payload.is_object()
                || row["type"]
                    .as_str()
                    .is_none_or(|k| k.is_empty() || k.len() > 256 || k == "session_meta")
                || !payload["forked_from_id"].is_null()
                || payload.get("session_id").is_some_and(|v| v != id)
                || payload.get("thread_id").is_some_and(|v| v != id)
                || payload.get("model_provider").is_some_and(|v| v != "openai")
                || (row["type"] == "turn_context" || payload.get("cwd").is_some())
                    && payload["cwd"].as_str() != cwd.to_str()
            {
                return false;
            }
            count += 1;
        }
        count != 0
    }
}

pub(super) struct Binding<'a> {
    plan: &'a NativePlan,
    selection: &'a AgentSelection,
    runtime: String,
    profile: String,
    domain: String,
}

impl<'a> Binding<'a> {
    pub(super) fn new(
        plan: &'a NativePlan,
        selection: &'a AgentSelection,
        record: &Record,
        executable: &Path,
        login: &Login,
        role: Option<&str>,
    ) -> Result<Self, E> {
        let runtime = roles::runtime(record, &[executable])?;
        let domain = match role {
            Some(role) if plan.delivery == Some(InstructionDelivery::Native) => {
                format!("codex-codemode-{role}-v2")
            }
            None if plan.delivery.is_none() => "codex-plan-v1".to_owned(),
            _ => return Err(E::PolicyUnsupported),
        };
        let policy = match role {
            None => Sha256::digest(b"sakti.codex.plan.read-only.v1"),
            Some(_) => Sha256::digest(domain.as_bytes()),
        };
        let profile = format!("{:x}", Sha256::digest(login.bind(policy.into())));
        Ok(Self {
            plan,
            selection,
            runtime,
            profile,
            domain,
        })
    }

    pub(super) fn restore(&self, home: &Path, cwd: &Path) -> Result<Option<Restored<'_>>, E> {
        let Some(saved) = &self.plan.previous else {
            return Ok(None);
        };
        if saved.selection != *self.selection
            || saved.runtime.as_ref() != Some(&self.runtime)
            || saved.profile != self.profile
            || saved.binding_salt != self.domain
            || saved.vibe_session.is_some()
            || self.plan.delivery.is_some()
                && saved.effective_model.as_deref().is_none_or(str::is_empty)
        {
            return Err(E::PolicyUnsupported);
        }
        if saved.history.len() > LIMIT * 2 {
            return Err(E::ReplyTooLarge);
        }
        let rollout: Rollout = serde_json::from_str(&saved.history).map_err(|_| E::Protocol)?;
        if !rollout.valid(cwd, &saved.session_id)
            || self.plan.delivery.is_some() && !rollout.valid_continuity(cwd, &saved.session_id)
            || self.plan.delivery.is_some()
                && rollout.latest_completed.as_deref().is_none_or(|id| {
                    id.is_empty() || id.len() > 256 || id.chars().any(char::is_control)
                })
        {
            return Err(E::PolicyUnsupported);
        }
        disk::write(&home.join(rollout.path), rollout.text.as_bytes())
            .map_err(|_| E::Unavailable)?;
        Ok(Some(Restored {
            id: &saved.session_id,
            latest_completed: rollout.latest_completed,
            effective_effort: rollout.effective_effort,
        }))
    }

    pub(super) fn save(
        &self,
        home: &Path,
        cwd: &Path,
        id: &str,
        path: &Path,
        selected_model: &str,
        tail: (Option<String>, Option<String>),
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
            .is_ok_and(|meta| meta.is_file() && meta.len() <= LIMIT as u64 && meta.nlink() == 1)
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
            latest_completed: tail.0,
            effective_effort: tail.1,
        };
        if !rollout.valid(cwd, id)
            || self.plan.delivery.is_some() && !rollout.valid_continuity(cwd, id)
            || fs::symlink_metadata(path).is_err()
        {
            return Err(E::PolicyUnsupported);
        }
        let mut selection = self.selection.clone();
        if self.plan.delivery.is_none() {
            selection.configuration.model = Some(selected_model.to_owned());
        }
        self.plan
            .completed
            .set(Checkpoint {
                selection,
                session_id: id.to_owned(),
                profile: self.profile.clone(),
                binding_salt: self.domain.clone(),
                runtime: Some(self.runtime.clone()),
                effective_model: self.plan.delivery.map(|_| selected_model.to_owned()),
                history: serde_json::to_string(&rollout).map_err(|_| E::Protocol)?,
                vibe_session: None,
            })
            .map_err(|_| E::Protocol)
    }
}
