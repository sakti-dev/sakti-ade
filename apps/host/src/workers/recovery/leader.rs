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
use sakti_runtime_contract::prompts::tools as tool_prompts;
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
        instructions: prompts::worker_recovery_assessment(),
        history: Vec::new(),
        prompt: serde_json::to_string(&job.evidence).ok()?,
    };
    let valid = {
        let mut conn = db.connect(crate::db::Policy::Worker).await.ok()?;
        store::still_claimed_sqlx(&mut conn, job).await.ok()?
    };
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
    crate::harnesses::toolkits::codemode::assessment::bind(
        runtime,
        request,
        mission,
        submission(result),
    )
}

fn submission(
    result: crate::harnesses::toolkits::Submitted,
) -> crate::harnesses::toolkits::Submission {
    use crate::harnesses::toolkits::Submission;
    use serde_json::json;
    Submission {
        name: "assessment.submit_worker_recovery_advice",
        description: tool_prompts::assessment::WORKER_RECOVERY,
        schema: json!({"type":"object","additionalProperties":false,
            "required":["action","reason","suggested_direction"],
            "properties":{"action":{"enum":["retry","ask_user"]},
                "reason":{"type":"string","maxLength":1024},
                "suggested_direction":{"type":["string","null"],"maxLength":4096}}}),
        validate: std::sync::Arc::new(|args| wire::validate(args).is_some()),
        result,
        human_approval: false,
    }
}

pub(crate) fn assessment_owner() -> crate::harnesses::toolkits::codemode::assessment::Owner {
    use crate::harnesses::toolkits::codemode::assessment::{
        Assignment, Owner, approved_inputs_sqlx,
    };
    use reylo::sqlx;
    use sha2::{Digest, Sha256};
    Owner {
        external: None, // all Worker run evidence is in the authorized ledger, not a live mount
        assignment: |db, id, parked| {
            Box::pin(async move {
                let expected = if parked { "unavailable" } else { "dispatching" };
                // Reuse the owning service's full authorization, dependencies and generation checks.
                let Some(job) = store::current_sqlx(&mut *db, id).await? else {
                    return Ok(None);
                };
                let row = sqlx::query(
                    "SELECT n.attempt_id,n.worker_version,n.phase_version,r.operation_id,
                        r.output,r.process_group,r.dispatch,w.permission_mode,a.base_commit,a.branch,a.path,a.directory_id,l.round,g.operation_id,g.graph,k.selection_json,w.error_code
                     FROM worker_recovery_notices n JOIN lifecycle_worker_attempts w USING(attempt_id)
                     JOIN slice_attempts a USING(attempt_id,build_id,slice_id,project_id)
                     JOIN worker_runs r ON r.attempt_id=w.attempt_id AND r.generation=w.version-1
                     JOIN lifecycle_state l USING(build_id) JOIN slice_generations g ON g.build_id=w.build_id AND g.state='ready'
                     JOIN worker_control k ON k.attempt_id=w.attempt_id WHERE n.notice_id=?1 AND n.state=?2",
                )
                .bind(id)
                .bind(expected)
                .fetch_optional(&mut *db)
                .await?;
                let Some(r) = row else {
                    return Ok(None);
                };
                let output: String = sqlx::Row::try_get(&r, 4)?;
                let graph: String = sqlx::Row::try_get(&r, 14)?;
                let identity = serde_json::json!([
                    sqlx::Row::try_get::<String, _>(&r, 0)?,
                    sqlx::Row::try_get::<i64, _>(&r, 1)?,
                    sqlx::Row::try_get::<i64, _>(&r, 2)?,
                    sqlx::Row::try_get::<String, _>(&r, 3)?,
                    format!("{:x}", Sha256::digest(output.as_bytes())),
                    sqlx::Row::try_get::<Option<i64>, _>(&r, 5)?,
                    sqlx::Row::try_get::<String, _>(&r, 6)?,
                    sqlx::Row::try_get::<String, _>(&r, 7)?,
                    sqlx::Row::try_get::<String, _>(&r, 8)?,
                    sqlx::Row::try_get::<String, _>(&r, 9)?,
                    sqlx::Row::try_get::<String, _>(&r, 10)?,
                    sqlx::Row::try_get::<String, _>(&r, 11)?,
                    sqlx::Row::try_get::<i64, _>(&r, 12)?,
                    sqlx::Row::try_get::<String, _>(&r, 13)?,
                    format!("{:x}", Sha256::digest(graph.as_bytes())),
                    sqlx::Row::try_get::<String, _>(&r, 15)?,
                    sqlx::Row::try_get::<String, _>(&r, 16)?,
                ]);
                let Some(inputs) = approved_inputs_sqlx(db, &job.build.mission_id).await? else {
                    return Ok(None);
                };
                let err = |e| sqlx::Error::Encode(Box::new(e));
                Ok(Some(Assignment {
                    mission: job.build.mission_id.clone(),
                    selection: job.selection,
                    authority: serde_json::to_string(&(job.build, identity, inputs))
                        .map_err(err)?,
                    instructions: prompts::worker_recovery_assessment(),
                    prompt: serde_json::to_string(&job.evidence).map_err(err)?,
                }))
            })
        },
        submission,
        publish: |db, parent, value| {
            Box::pin(async move {
                let advice = wire::validate(value)
                    .ok_or_else(|| sqlx::Error::Protocol("invalid advice".into()))?;
                let raw = serde_json::to_string(&advice)
                    .map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
                if sqlx::query(
                    "UPDATE worker_recovery_notices SET state='ready',advice_json=? WHERE notice_id=? AND state='unavailable'",
                )
                .bind(raw)
                .bind(parent)
                .execute(db)
                .await?
                .rows_affected()
                    != 1
                {
                    return Err(sqlx::Error::Protocol("stale recovery notice".into()));
                }
                Ok(())
            })
        },
    }
}
