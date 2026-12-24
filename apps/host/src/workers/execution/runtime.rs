use super::{
    PermissionProof, Service, WorkerEvent, WorkerPort, WorkerRun, native_resume,
    store::{self, Exit, Job},
};
use crate::{
    builds::{
        git::{self, Location, Stop},
        prepare::{verify, verify_identity},
    },
    db,
    harnesses::{Harnesses, WorkerSignal},
    lifecycle_contract::PermissionMode,
    work_slices::{store::uuid, trees},
};
use reylo::sqlx;
use sakti_protocol::{BuildWorktree, WorktreePreparationStatus};
use sakti_runtime_contract::{DispatchState, RunErrorCode as Code, RunFailure};
use serde_json::json;
use std::{path::Path, sync::Arc, time::Duration};
use tokio::{
    sync::{mpsc, watch},
    time::{Instant, sleep_until},
};

pub(super) fn gone(group: i32) -> bool {
    // Probe only, never signal a process based on a stale numeric identifier.
    group > 1
        && unsafe { libc::kill(-group, 0) } < 0
        && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

impl WorkerRun {
    // Operator detail belongs in the Host log, never in a provider prompt,
    // the Worker transcript or a new public run/status error code.
    pub(super) fn reject_context(&self, reason: &'static str) -> Code {
        let operation = uuid(&self.operation_id);
        tracing::warn!(
            event = "worker_context_rejected",
            operation_id = operation.as_deref(),
            reason,
        );
        Code::UnsupportedConfiguration
    }
}

pub(crate) fn managed_port(harnesses: Harnesses) -> WorkerPort {
    Arc::new(move |run, events, stop| {
        let h = harnesses.clone();
        Box::pin(async move {
            let pre = |code| RunFailure {
                code,
                dispatch: DispatchState::NotDispatched,
            };
            if run.permission_mode != PermissionMode::FullAccess
                || run.selection.configuration.agent_id != "mistral-vibe"
                || run.checkpoint.is_some()
                || run.answer.is_some()
            {
                // No durable ACP request continuation proof for Ask or Accept Edits.
                return Err(pre(Code::PolicyUnsupported));
            }
            if run.cwd
                != trees::path(
                    &run.data_root,
                    &run.build.mission_id,
                    &run.attempt.attempt_id,
                )
                || git::exact(&run.cwd).is_err()
                || run.attempt.build_id != run.build.build_id
                || run
                    .selection
                    .profile_id
                    .as_ref()
                    .is_some_and(|id| uuid(id).as_ref() != Some(id))
                || run.selection.configuration.options.iter().any(|(k, v)| {
                    k.trim().is_empty() || k.len() > 64 || v.trim().is_empty() || v.len() > 256
                })
                || run.selection.configuration.options.len() > 32
                || run
                    .selection
                    .configuration
                    .model
                    .as_ref()
                    .is_some_and(|m| m.trim().is_empty() || m.len() > 256)
            {
                return Err(pre(Code::UnsupportedConfiguration));
            }
            let input = json!({"operation":run.operation_id,"build":run.build,"attempt":run.attempt,
                               "slice":run.slice,"specification":run.specification});
            let prompt = sakti_runtime_contract::prompts::worker_task(&input);
            let prompt = run.task_prompt_sqlx(prompt, false).await.map_err(pre)?;
            if *stop.borrow() || stop.has_changed().is_err() || events.is_closed() {
                return Err(pre(Code::Cancelled));
            }
            let (signals, mut rx) = mpsc::channel(8);
            let forward = async move {
                while let Some(signal) = rx.recv().await {
                    let event = match signal {
                        WorkerSignal::Launched(pid, ack) => WorkerEvent::Launched(pid, ack),
                        WorkerSignal::Native(event) => WorkerEvent::Native(event),
                        WorkerSignal::Dispatch(ack) => WorkerEvent::Dispatch(ack),
                        WorkerSignal::Text(text) => WorkerEvent::Text(text),
                        WorkerSignal::ReapFailed => WorkerEvent::ReapFailed,
                    };
                    if events.send(event).await.is_err() {
                        break;
                    }
                }
            };
            let launch = h.worker_turn(
                &run.data_root,
                &run.cwd,
                &run.selection.configuration,
                prompt,
                signals,
                stop,
                &run.operation_id,
            );
            let (result, ()) = tokio::join!(launch, forward);
            result
        })
    })
}

pub(super) async fn check(job: &Job, completed: bool, stop: &Stop) -> Result<String, &'static str> {
    check_tree(job, completed, false, stop).await
}

// Mid-turn checks allow the Worker's own uncommitted edits, but not another
// projection, branch, registration, replaced directory or unrelated history.
async fn check_tree(
    job: &Job,
    completed: bool,
    mid_turn: bool,
    stop: &Stop,
) -> Result<String, &'static str> {
    const CHANGED: &str = "worktree_changed";
    let run = &job.run;
    let root = &run.data_root;
    let member = job
        .ledger
        .members
        .iter()
        .find(|m| m.id == run.attempt.project_id)
        .ok_or(CHANGED)?;
    let loc: Location = serde_json::from_str(&member.location).map_err(|_| CHANGED)?;
    let mission = root
        .join("missions")
        .join(&run.build.mission_id)
        .join("worktrees")
        .join(&member.id);
    let cwd = &run.cwd;
    if mission != Path::new(&member.path)
        || !run.workspace_address_matches()
        || (run.mission_workspace()
            && (job.branch != member.branch || job.directory != member.directory_id))
        || cwd.starts_with(&loc.root)
        || cwd.starts_with(&loc.common)
        || loc.root.starts_with(cwd)
        || git::location(loc.root.clone(), stop)
            .await
            .map_err(|_| CHANGED)?
            != loc
    {
        return Err(CHANGED);
    }
    let mut tree = BuildWorktree {
        project_id: member.id.clone(),
        base_branch: member.base_branch.clone(),
        base_commit: member.base_commit.clone(),
        branch: member.branch.clone(),
        path: Some(member.path.clone()),
        status: WorktreePreparationStatus::Ready,
        error_code: None,
    };
    verify_identity(&loc, &mission, &tree, &member.directory_id, stop)
        .await
        .map_err(|_| CHANGED)?;
    tree.branch.clone_from(&job.branch);
    tree.path = Some(cwd.to_str().ok_or(CHANGED)?.to_owned());
    verify_identity(&loc, cwd, &tree, &job.directory, stop)
        .await
        .map_err(|_| CHANGED)?;
    let branch = format!("refs/heads/{}", job.branch);
    let tip = git::tip(&loc.root, &branch, stop)
        .await
        .map_err(|_| CHANGED)?;
    let recovery_commit = job.binding.as_ref().and_then(|b| b.recovery.as_ref());
    if let Some(boundary) = job.boundary.as_ref().or(recovery_commit) {
        if !git::oid(boundary)
            || (!run.mission_workspace() && !mid_turn && !completed && tip != *boundary)
        {
            return Err(CHANGED);
        }
        // A later turn cannot discard the accumulated, already acknowledged result.
        git::run(
            &loc.root,
            &["merge-base", "--is-ancestor", boundary, &tip],
            stop,
        )
        .await
        .map_err(|_| CHANGED)?;
    } else if !run.mission_workspace()
        && !mid_turn
        && !completed
        && run.checkpoint.is_none()
        && tip != job.pin
    {
        return Err(CHANGED);
    }
    git::run(
        &loc.root,
        &["merge-base", "--is-ancestor", &job.pin, &tip],
        stop,
    )
    .await
    .map_err(|_| CHANGED)?;
    tree.base_commit.clone_from(&tip);
    if completed || (!run.mission_workspace() && !mid_turn && run.checkpoint.is_none()) {
        git::no_filters(cwd, stop).await.map_err(|_| CHANGED)?;
        if !git::run(
            cwd,
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=all",
                "--ignore-submodules=none",
            ],
            stop,
        )
        .await
        .map_err(|_| CHANGED)?
        .is_empty()
        {
            return Err("dirty_worktree");
        }
        verify(&loc, cwd, &tree, &job.directory, stop)
            .await
            .map_err(|_| CHANGED)?;
    } else if !crate::builds::prepare::registration(&loc, cwd, &tree, stop)
        .await
        .map_err(|_| CHANGED)?
    {
        return Err(CHANGED);
    }
    if git::stamp(cwd).map_err(|_| CHANGED)? != job.directory
        || git::tip(&loc.root, &branch, stop)
            .await
            .map_err(|_| CHANGED)?
            != tip
    {
        return Err(CHANGED);
    }
    Ok(tip)
}

pub(super) fn code(e: Code) -> &'static str {
    match e {
        Code::Unavailable | Code::StartupBusy => "runtime_unavailable",
        Code::AuthRequired => "auth_required",
        Code::PolicyUnsupported => "policy_unsupported",
        Code::UnsupportedConfiguration => "unsupported_configuration",
        Code::Protocol => "protocol_error",
        Code::ProviderFailed | Code::SubscriptionInactive => "provider_failed",
        Code::Timeout => "runtime_timeout",
        Code::ReplyTooLarge => "reply_too_large",
        Code::Cancelled => "runtime_cancelled",
        Code::IndexUnavailable => "index_unavailable",
    }
}

impl Service {
    async fn record_action(
        &self,
        job: &Job,
        proof: PermissionProof,
        summary: String,
        automatic: bool,
        ack: tokio::sync::oneshot::Sender<bool>,
    ) -> Result<(), &'static str> {
        let saved = job.clone();
        let accepted = self
            .write(async move |c| {
                store::request_action(c, &saved, &proof, &summary, automatic).await
            })
            .await
            .map_err(|_| "invalid_permission")?;
        if ack.send(accepted).is_err() || !accepted {
            return Err("invalid_permission");
        }
        Ok(())
    }

    // Never block the drive loop waiting for a human. A pending ack belongs
    // to this one live process. No transaction spans Git or the socket.
    async fn poll_action(
        &self,
        job: &Job,
        exit: &mut Exit,
        host: &Stop,
        local: &Stop,
    ) -> Result<(), &'static str> {
        let Some((proof, ack)) = &exit.pending else {
            return Ok(());
        };
        if ack.is_closed() || exit.error.is_some() || exit.reap_failed {
            return Err("stale_state");
        }
        let op = job.run.operation_id.clone();
        let key = proof.clone();
        let Some(allow) = async {
            let mut c = self.db.connect(db::Policy::Worker).await?;
            store::decision(&mut c, &op, &key).await
        }
        .await
        .map_err(|_| "stale_state")?
        else {
            return Ok(());
        };
        if allow {
            check_tree(job, false, true, host).await?;
        }
        if ack.is_closed() || super::stopping(host) || super::stopping(local) {
            return Err("stale_state");
        }
        let (proof, ack) = exit.pending.take().ok_or("stale_state")?;
        let saved = job.clone();
        let gate = (host.clone(), local.clone());
        let claimed = self
            .write(async move |c| {
                if super::stopping(&gate.0) || super::stopping(&gate.1) {
                    return Ok(false);
                }
                store::authorize(c, &saved, &proof, allow).await
            })
            .await
            .map_err(|_| "store_unavailable")?;
        if !claimed || super::stopping(host) || super::stopping(local) {
            return Err("stale_state");
        }
        // Service::write has committed the decision CAS and receipt.
        ack.send(allow).map_err(|_| "permission_action_uncertain")
    }

    async fn event(
        &self,
        job: &Job,
        event: WorkerEvent,
        exit: &mut Exit,
        host: &Stop,
        local: &Stop,
    ) -> Result<(), &'static str> {
        let saved = job.clone();
        let id = job.run.operation_id.clone();
        let attempt = job.run.attempt.attempt_id.clone();
        if exit.native.is_some()
            && matches!(
                &event,
                WorkerEvent::Permission { .. } | WorkerEvent::Parked(_)
            )
        {
            // Native sessions cannot park or resume legacy approval state.
            return Err("protocol_error");
        }
        if exit.native.is_some()
            && !exit.sent
            && !matches!(
                &event,
                WorkerEvent::Launched(..)
                    | WorkerEvent::Native(_)
                    | WorkerEvent::Dispatch(_)
                    | WorkerEvent::ReapFailed
            )
        {
            // Historical text and requests cannot become output or grants.
            return Err("protocol_error");
        }
        match event {
            WorkerEvent::Native(event) => {
                if !exit.launched || exit.sent || exit.error.is_some() || exit.reap_failed {
                    return Err("stale_state");
                }
                self.negotiate(
                    job,
                    exit.native.as_mut().ok_or("policy_unsupported")?,
                    event,
                    host,
                    local,
                )
                .await?;
            }
            WorkerEvent::Launched(pid, ack) => {
                if let Some(turn) = &exit.native {
                    if exit.launched
                        || ack.is_closed()
                        || super::stopping(host)
                        || super::stopping(local)
                    {
                        return Err("stale_state");
                    }
                    self.native.verify(job, turn, false).await?;
                }
                let accepted = self
                    .write(async move |c| {
                        let recorded = sqlx::query(
                            "UPDATE worker_runs SET process_group=?
                        WHERE operation_id=? AND process_group IS NULL AND reaped=0",
                        )
                        .bind(i64::from(pid))
                        .bind(&id)
                        .execute(&mut *c)
                        .await?
                        .rows_affected()
                            == 1;
                        Ok(recorded && store::valid(c, &saved, "running").await?)
                    })
                    .await
                    .map_err(|_| "store_unavailable")?;
                if !accepted {
                    return Err("stale_state");
                }
                exit.launched = true;
                if ack.send(()).is_err()
                    && (job.run.follow_up.is_some() || exit.native.is_some() || job.workspace)
                {
                    return Err("stale_state");
                }
            }
            WorkerEvent::Dispatch(ack) => {
                // Setup may have taken time. Recheck at the last send barrier,
                // outside SQLite; never trust the earlier launch observation.
                let chat = job.run.follow_up.is_some();
                if chat || exit.native.is_some() || job.workspace {
                    if exit.error.is_some() || exit.reap_failed {
                        return Err("stale_state");
                    }
                    check(job, false, host).await?;
                }
                let native = exit.native.clone();
                if let Some(turn) = &native {
                    self.native.verify(job, turn, false).await?;
                }
                #[cfg(test)]
                if native.is_some() {
                    super::conformance::crash_cut(&job.run);
                }
                let gates = (host.clone(), local.clone());
                let accepted = self
                    .write(async move |c| {
                        Ok(!super::stopping(&gates.0)
                            && !super::stopping(&gates.1)
                            && native_resume::dispatch(c, &saved, native.as_ref()).await?)
                    })
                    .await
                    .map_err(|_| "store_unavailable")?;
                if !accepted {
                    return Err("stale_state");
                }
                exit.sent = true;
                exit.activity_start = Some(super::activity::now());
                if ack.send(()).is_err() && (chat || exit.native.is_some() || job.workspace) {
                    return Err("dispatch_uncertain");
                }
            }
            WorkerEvent::Activity(event) => {
                if let Some(started) = exit.activity_start
                    && db::write_sqlite(
                        &self.db.0.join("host.sqlite3"),
                        db::Policy::Worker,
                        async move |db| super::activity::record(db, &id, started, event).await,
                    )
                    .await
                    .is_err()
                {
                    tracing::warn!(event = "worker_activity_store_unavailable");
                }
            }
            WorkerEvent::Text(text) => {
                let native = exit.native.clone();
                if text.len() > 32768
                    || !self
                        .write(async move |c| {
                            if let Some(turn) = native
                                && !turn.public(&mut *c, &saved, &text).await?
                            {
                                return Ok(false);
                            }
                            let len = i64::try_from(text.len())
                                .map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
                            Ok(sqlx::query(
                                "UPDATE worker_runs SET output=output || ? WHERE operation_id=? AND reaped=0
                                 AND length(CAST(output AS BLOB)) + ? <= 32768",
                            )
                            .bind(&text)
                            .bind(&id)
                            .bind(len)
                            .execute(c)
                            .await?
                            .rows_affected()
                                == 1)
                        })
                        .await
                        .map_err(|_| "store_unavailable")?
                {
                    return Err("reply_too_large");
                }
            }
            WorkerEvent::CompletionReport(report, ack) => {
                if !exit.sent
                    || report.trim().is_empty()
                    || report.len() > 32768
                    || !self
                        .write(async move |c| {
                            Ok(store::valid(&mut *c, &saved, "running").await?
                                && sqlx::query(
                                    "UPDATE worker_runs SET output=?2
                        WHERE operation_id=?1 AND reaped=0 AND dispatch='dispatched'
                        AND EXISTS(SELECT 1 FROM toolkit_worker_reports f WHERE f.operation_id=?1
                            AND json_extract(f.report,'$.report')=?2)",
                                )
                                .bind(&id)
                                .bind(&report)
                                .execute(c)
                                .await?
                                .rows_affected()
                                    == 1)
                        })
                        .await
                        .map_err(|_| "store_unavailable")?
                {
                    return Err("stale_state");
                }
                ack.send(()).map_err(|_| "stale_state")?;
            }
            WorkerEvent::RequestAction {
                proof,
                summary,
                ack,
            } => {
                self.record_action(job, proof, summary, false, ack).await?;
            }
            WorkerEvent::AuthorizeAction { proof, ack } => {
                if !exit.sent || exit.pending.is_some() || exit.parked.is_some() {
                    let _ = ack.send(false);
                    return Err("invalid_permission");
                }
                exit.pending = Some((proof, ack));
            }
            WorkerEvent::Permission {
                permission_id,
                summary,
            } => {
                if job.run.permission_mode != PermissionMode::FullAccess
                    || exit.permission.is_some()
                    || exit.parked.is_some()
                    || uuid(&permission_id).as_ref() != Some(&permission_id)
                    || summary.len() > 1024
                    || summary.trim().is_empty()
                    || summary.chars().any(char::is_control)
                {
                    return Err("invalid_permission");
                }
                let request = permission_id.clone();
                self.write(async move |c| {
                    sqlx::query(
                        "INSERT INTO worker_permissions(permission_id,attempt_id,operation_id,summary)
                         VALUES(?,?,?,?)",
                    )
                    .bind(&request)
                    .bind(&attempt)
                    .bind(&id)
                    .bind(&summary)
                    .execute(c)
                    .await
                })
                .await
                .map_err(|_| "invalid_permission")?;
                exit.permission = Some(permission_id);
            }
            WorkerEvent::Parked(token) => {
                if exit.parked.is_some() || token.trim().is_empty() || token.len() > 4096 {
                    return Err("unproven_pause");
                }
                exit.parked = Some(token);
            }
            WorkerEvent::ReapFailed => exit.reap_failed = true,
        }
        Ok(())
    }

    pub(super) async fn drive(&self, job: &Job, host: &Stop, local: &Stop, exit: &mut Exit) {
        let (events, mut rx) = mpsc::channel(16);
        let (stop, signal) = watch::channel(false);
        let (port, mut run) = if let Some(native) = &exit.native {
            // Never launch after a stop that raced blocking inventory checks.
            let selected = tokio::select! {
                biased;
                () = git::stopped(host.clone()) => return,
                () = git::stopped(local.clone()) => return,
                result = tokio::time::timeout(
                    Duration::from_secs(30), self.native.port(job, native),
                ) => result.unwrap_or(Err("runtime_timeout")),
            };
            match selected {
                Ok(port) => {
                    // A pause/cancel or superseding generation may have won
                    // while inventory rehashed the installation.
                    let saved = job.clone();
                    let current = async {
                        let mut c = self.db.connect(db::Policy::Worker).await?;
                        native_resume::current(&mut c, &saved, false).await
                    }
                    .await;
                    match current {
                        Ok(true) => (port, job.run.native_input()),
                        result => {
                            exit.error = Some(if result.is_err() {
                                "store_unavailable"
                            } else {
                                "stale_state"
                            });
                            return;
                        }
                    }
                }
                Err(code) => {
                    exit.error = Some(code);
                    return;
                }
            }
        } else {
            (self.port.clone(), job.run.clone())
        };
        let projects = if run.attempt.slice_id == "builder" {
            match async {
                let mut conn = self.db.connect(db::Policy::Worker).await?;
                run.workflow_projects(&mut conn).await
            }
            .await
            {
                Ok(projects) => projects,
                Err(_) => {
                    exit.error = Some("store_unavailable");
                    return;
                }
            }
        } else {
            vec![run.slice.project_id.clone()]
        };
        run.required_skills = match crate::projects::workflow_skills::load(
            &run.data_root,
            projects,
            crate::projects::workflow_skills::Role::Build,
        )
        .await
        {
            Ok(skills) => skills,
            Err(message) => {
                let operation = run.operation_id.clone();
                let _ = self
                    .write(async move |c| {
                        sqlx::query(
                            "UPDATE worker_runs SET output=? WHERE operation_id=? AND reaped=0",
                        )
                        .bind(&message)
                        .bind(&operation)
                        .execute(c)
                        .await
                    })
                    .await;
                exit.error = Some("unsupported_configuration");
                return;
            }
        };
        if super::stopping(host) || super::stopping(local) {
            return;
        }
        // A restarted Host can prove only the pre-port side of this marker.
        // Record it before the adapter future can see the request.
        let saved = job.clone();
        let skills = super::workspace::digest(run.required_skills.as_bytes());
        let gates = (host.clone(), local.clone());
        if !self
            .write(async move |c| {
                if super::stopping(&gates.0) || super::stopping(&gates.1) {
                    return Ok(false);
                }
                super::workspace::offer(c, &saved, &skills).await
            })
            .await
            .unwrap_or(false)
        {
            exit.error = Some("stale_state");
            return;
        }
        let mut future = port(run, events, signal);
        let mut open = true;
        let mut reap_deadline = None;
        let mut poll = tokio::time::interval(Duration::from_millis(80));
        loop {
            let mut halt = false;
            tokio::select! {
                result = &mut future => {
                    match result {
                        Ok(()) if exit.native.is_some() && !exit.sent => {
                            exit.error.get_or_insert("protocol_error");
                        }
                        Ok(()) => exit.sent = true,
                        Err(failure) => {
                            exit.sent |= failure.dispatch==DispatchState::Dispatched;
                            exit.error.get_or_insert(code(failure.code));
                        }
                    }
                    break;
                }
                () = async {
                    if let Some(deadline) = reap_deadline {
                        sleep_until(deadline).await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => {
                    // A misbehaving port must never give back its reservation.
                    exit.sent = true;
                    exit.reap_failed = true;
                    break;
                }
                () = git::stopped(host.clone()), if !*stop.borrow() => halt = true,
                () = git::stopped(local.clone()), if !*stop.borrow() => halt = true,
                _ = poll.tick(), if !*stop.borrow() => {
                    let saved = job.clone();
                    let still_valid = async {
                        let mut c = self.db.connect(db::Policy::Worker).await?;
                        store::valid(&mut c, &saved, "running").await
                    }
                    .await;
                    match still_valid {
                        Ok(true) => {
                            if let Err(code) = self.poll_action(job, exit, host, local).await {
                                exit.error = Some(code);
                                halt = true;
                            }
                        }
                        Err(error) if super::contended(&error) => {}
                        _ => halt = true,
                    }
                }
                event = rx.recv(), if open => {
                    if let Some(event) = event {
                        if let Err(code) = self.event(job,event,exit,host,local).await {
                            exit.error = Some(code);
                            halt = true;
                        }
                    } else {
                        open = false;
                    }
                }
            }
            if halt && !*stop.borrow() {
                exit.pending = None;
                stop.send_replace(true);
                reap_deadline = Some(Instant::now() + Duration::from_secs(8));
            }
        }
        exit.pending = None;
        rx.close();
        while let Ok(event) = rx.try_recv() {
            if let Err(code) = self.event(job, event, exit, host, local).await {
                exit.error = Some(code);
            }
        }
    }
}
