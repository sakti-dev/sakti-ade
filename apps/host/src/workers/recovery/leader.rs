//! One advisory turn with a scoped submission and no Worker credentials or prior sessions.
use super::{
    store::{self, Job},
    wire,
};
use crate::builds::{
    directory::Dir,
    git::{self, Stop},
};
use crate::work_slices::store::Store;
use sakti_runtime_contract::prompts;
use sakti_runtime_contract::{DispatchState, RunEvent, RunPort, RunPurpose, RunRequest};
use std::{
    fs::{self, OpenOptions},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

struct PrivateDir {
    path: PathBuf,
    identity: String,
    _owned: Dir,
}

impl PrivateDir {
    fn new(root: &Path) -> Option<Self> {
        let base = root.join("leader-cwd");
        let name = Uuid::new_v4().to_string();
        let dir = Dir::walk(&base, true).ok()?.reserve(&name).ok()?;
        let cwd = Self {
            path: base.join(name),
            identity: dir.identity().ok()?,
            _owned: dir,
        };
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(&cwd.path)
            .ok()?;
        let meta = file.metadata().ok()?;
        if cwd.identity != format!("{}:{}", meta.dev(), meta.ino()) {
            return None;
        }
        file.set_permissions(fs::Permissions::from_mode(0o700))
            .ok()?;
        if fs::read_dir(&cwd.path).ok()?.next().is_some() {
            return None;
        }
        Some(cwd)
    }
}

impl Drop for PrivateDir {
    fn drop(&mut self) {
        if Dir::walk(&self.path, false)
            .and_then(|d| d.identity())
            .is_ok_and(|id| id == self.identity)
        {
            // Never recursively remove provider-created files.
            let _ = fs::remove_dir(&self.path);
        }
    }
}

pub(super) async fn request(
    db: &Store,
    job: &Job,
    stop: Stop,
    bind: impl FnOnce(&RunRequest, String, crate::harnesses::toolkits::Submitted) -> RunPort,
) -> Option<wire::Advice> {
    let root = db.0.as_path();
    let cwd = PrivateDir::new(root)?;
    let req = RunRequest {
        attempt_id: job.notice.clone(),
        selection: job.selection.clone(),
        data_dir: root.to_path_buf(),
        cwd: cwd.path.clone(),
        purpose: RunPurpose::Specify,
        instructions: prompts::with_common(prompts::WORKER_ADVICE),
        history: Vec::new(),
        prompt: serde_json::to_string(&job.evidence).ok()?,
    };
    let saved = job.clone();
    let valid = db
        .db(move |db| store::still_claimed(db, &saved))
        .await
        .ok()?;
    if !valid || super::stopping(&stop) {
        return None;
    }
    let (tx, mut rx) = mpsc::channel(16);
    let (cancel, cancelled) = watch::channel(false);
    // Stop must also reach a provider that closes its event channel before
    // reaping its child. Never drop the adapter future while it is running.
    let drain = async {
        let mut text = String::new();
        let mut rejected = false;
        while let Some(RunEvent::TextDelta(chunk)) = rx.recv().await {
            if !rejected && chunk.len() > wire::MAX_RESPONSE - text.len() {
                rejected = true;
                cancel.send_replace(true);
            }
            if !rejected {
                text.push_str(&chunk);
            }
        }
        (text, rejected)
    };
    let result = crate::harnesses::toolkits::Submitted::default();
    let run = bind(&req, job.build.mission_id.clone(), result.clone());
    let exchange = async { tokio::join!(run(req, tx, cancelled), drain) };
    tokio::pin!(exchange);
    let (outcome, (_, rejected)) = tokio::select! {
        result = &mut exchange => result,
        _ = git::stopped(stop.clone()) => {
            cancel.send_replace(true);
            exchange.await
        }
    };
    if rejected || super::stopping(&stop) {
        return None;
    }
    match outcome {
        Ok(_) => result.get().and_then(wire::validate),
        // No replay even if this particular provider can prove non-dispatch.
        Err(failure) => match failure.dispatch {
            DispatchState::NotDispatched | DispatchState::Dispatched => None,
        },
    }
}

pub(crate) fn tools(
    runtime: &crate::harnesses::Harnesses,
    request: &RunRequest,
    mission: String,
    result: crate::harnesses::toolkits::Submitted,
) -> RunPort {
    use crate::harnesses::toolkits::{Submission, codemode::assessment};
    use serde_json::json;
    assessment::bind(
        runtime,
        request,
        mission,
        Submission {
            name: "assessment.submit_worker_recovery_advice",
            description: "Record non-binding recovery advice. This does not retry or change any Worker.",
            schema: json!({"type":"object","additionalProperties":false,
            "required":["action","reason","suggested_direction"],
            "properties":{"action":{"enum":["retry","ask_user"]},
                "reason":{"type":"string","maxLength":1024},
                "suggested_direction":{"type":["string","null"],"maxLength":4096}}}),
            validate: std::sync::Arc::new(|args| wire::validate(args).is_some()),
            result,
            human_approval: false,
        },
    )
}
