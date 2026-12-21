//! Exact-Slice recovery. An address locates a row; it never grants authority.
//! Only a newly committed successor enters this Host's in-memory execution queue.
use super::{
    Service, WorkerRun, chat, handoff, native_resume, runtime,
    store::{self, Job},
};
use crate::{
    db::plan::RecoveryTarget as Target,
    lifecycle_contract::{AttemptKey, BuildKey},
    work_slices::store as slices,
};
use rusqlite::{Connection, Error, OptionalExtension, Result as Db, Transaction, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;
use uuid::Uuid;

pub(crate) fn install(tx: &Transaction<'_>) -> Db<()> {
    tx.execute_batch(include_str!("workspace.sql"))?;
    for sql in [
        "SELECT build_id,slice_id,target FROM worker_workspace_targets",
        "SELECT operation_id,authority,round,phase_version,offered,skills FROM worker_workspace_seals",
        "SELECT prior,successor,target,request_id,round,phase_version FROM worker_workspace_claims",
    ] {
        tx.prepare(sql)?;
    }
    Ok(())
}
fn table(c: &Connection, t: &str) -> Db<bool> {
    c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?)",
        [t],
        |r| r.get(0),
    )
}
pub(super) fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
fn authority(c: &Connection, j: &Job) -> Db<String> {
    let r = &j.run;
    let members: Vec<_> = j
        .ledger
        .members
        .iter()
        .map(|m| {
            (
                &m.id,
                &m.base_branch,
                &m.base_commit,
                &m.branch,
                &m.location,
                &m.path,
                &m.directory_id,
            )
        })
        .collect();
    let assignment = handoff::read(c, &r.attempt.attempt_id)?.ok_or(Error::InvalidQuery)?;
    let refs = crate::builds::reference_delivery::approved(
        c,
        &r.build.build_id,
        &r.specification,
        Some(&r.attempt.project_id),
    )?;
    let workflow: Option<String> = if table(c, "project_onboarding")? {
        c.query_row("SELECT json_extract(document,'$.workflow') FROM project_onboarding WHERE project_id=? AND json_extract(document,'$.state')='done'",
            [&r.attempt.project_id],|row|row.get(0)).optional()?.flatten()
    } else {
        None
    };
    let bytes = serde_json::to_vec(&(
        (
            &r.build,
            &r.attempt,
            &r.slice,
            &r.specification,
            &r.selection,
            &r.native_epoch,
            r.permission_mode,
        ),
        (
            &j.directory,
            &j.branch,
            &j.pin,
            &r.cwd,
            members,
            &j.previous_selection,
            &assignment.slice,
            &assignment.specification,
            &assignment.requirements,
            refs,
            workflow,
        ),
    ))
    .map_err(|_| Error::InvalidQuery)?;
    Ok(digest(&bytes))
}
pub(super) fn capture(c: &Connection, j: &Job) -> Db<()> {
    if table(c, "worker_workspace_seals")? {
        if handoff::read(c, &j.run.attempt.attempt_id)?.is_none() {
            return if j.workspace {
                Err(Error::InvalidQuery)
            } else {
                Ok(())
            };
        }
        let sealed = match authority(c, j) {
            Ok(hash) => hash,
            // A missing/corrupt optional context must not shut down the existing
            // Worker scheduler. The dispatch path retains its own error surface,
            // and the incomplete reservation is never recoverable here.
            Err(_) if !j.workspace => return Ok(()),
            Err(e) => return Err(e),
        };
        c.execute("INSERT INTO worker_workspace_seals(operation_id,authority,round,phase_version) VALUES(?,?,?,?)",
            params![j.run.operation_id,sealed,j.phase.0,j.phase.1])?;
    }
    Ok(())
}
pub(super) fn offer(c: &Connection, j: &Job, skills: &str) -> Db<bool> {
    if !table(c, "worker_workspace_seals")? {
        return Ok(!j.workspace);
    }
    if !c.query_row(
        "SELECT EXISTS(SELECT 1 FROM worker_workspace_seals WHERE operation_id=?)",
        [&j.run.operation_id],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(!j.workspace);
    }
    if !store::valid(c, j, "running")? {
        return Ok(false);
    }
    // New opted-in successor must retain the original proven instructions.
    Ok(c.execute("UPDATE worker_workspace_seals SET offered=1,skills=?2 WHERE operation_id=?1 AND offered=0 AND authority=?3
        AND NOT EXISTS (SELECT 1 FROM worker_workspace_claims x JOIN worker_workspace_seals p ON p.operation_id=x.prior
          WHERE x.successor=?1 AND coalesce(p.skills,?4)!=?2)",
        params![j.run.operation_id,skills,authority(c,j)?,digest(b"")])?==1)
}
fn parked_operation(c: &Connection, r: &WorkerRun) -> Db<bool> {
    if !table(c, "worker_workspace_claims")? {
        return Ok(false);
    }
    c.query_row("SELECT EXISTS(SELECT 1 FROM worker_workspace_claims q
      JOIN worker_workspace_targets t USING(target) JOIN lifecycle_state s ON s.build_id=t.build_id
      JOIN worker_runs n ON n.operation_id=q.successor
      JOIN lifecycle_current_workers x ON x.attempt_id=n.attempt_id AND x.build_id=t.build_id AND x.slice_id=t.slice_id
      JOIN workspace_recovery_results a ON a.request_id=q.request_id AND a.mission_id=q.target AND a.attempt_id=q.prior AND a.outcome='resumed'
      WHERE q.successor=? AND n.attempt_id=? AND x.build_id=? AND x.slice_id=? AND x.project_id=?
        AND q.round=s.round AND q.phase_version=s.version AND s.phase='build' AND s.blocker IS NULL AND s.review_id IS NULL)",
        params![r.operation_id,r.attempt.attempt_id,r.build.build_id,r.slice.id,r.slice.project_id],|row|row.get(0))
}
// A claimed physical operation may never fall back to Mission-wide authority.
pub(crate) fn dispatch_phase(c: &Connection, r: &WorkerRun) -> Db<bool> {
    if table(c, "worker_workspace_claims")?
        && c.query_row(
            "SELECT EXISTS(SELECT 1 FROM worker_workspace_claims WHERE successor=?)",
            [&r.operation_id],
            |row| row.get::<_, bool>(0),
        )?
    {
        if !parked_operation(c, r)?
            || !crate::agents::runtime_enabled(c, &r.selection.configuration.agent_id)?
        {
            return Ok(false);
        }
        let Some(ledger) = store::authorized(c, &r.build.mission_id)? else {
            return Ok(false);
        };
        let Some((branch, pin, directory, generation, round, version)) = c
            .query_row(
                "SELECT w.branch,w.base_commit,w.directory_id,n.generation,q.round,q.phase_version
             FROM worker_workspace_claims q JOIN worker_runs n ON n.operation_id=q.successor
             JOIN lifecycle_worker_attempts w USING(attempt_id) WHERE q.successor=?",
                [&r.operation_id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                },
            )
            .optional()?
        else {
            return Ok(false);
        };
        let job = Job {
            run: r.clone(),
            ledger,
            branch,
            pin,
            directory,
            generation,
            phase: (round, version),
            workspace: true,
            previous_selection: r.selection.clone(),
            boundary: None,
            finalize: false,
            binding: None,
        };
        return store::valid(c, &job, "running");
    }
    c.query_row("SELECT EXISTS(SELECT 1 FROM lifecycle_state WHERE build_id=? AND phase='build' AND resume_required=0)",
        [&r.build.build_id],|row|row.get(0))
}
pub(super) fn running_authority(c: &Connection, j: &Job) -> Db<bool> {
    let Ok(seal) = authority(c, j) else {
        return Ok(false);
    };
    Ok(parked_operation(c, &j.run)?
        && c.query_row(
            "SELECT authority=?2 FROM worker_workspace_seals WHERE operation_id=?1",
            params![j.run.operation_id, seal],
            |r| r.get::<_, bool>(0),
        )
        .optional()?
        .unwrap_or(false))
}

const STALE: &str = "This is no longer the current Worker generation.";
const UNSAFE: &str =
    "The Worker may have received its prompt or performed work. Its effects cannot be replayed.";
const PHASE: &str = "The approved Build, dependency, hold, or Work Slice assignment changed.";
const AUTH: &str = "The Worker selection, permission mode, checkout, or frozen inputs changed.";
const EFFECT: &str =
    "A tool, approval, chat, report, or integration already owns this Worker boundary.";
const PROOF: &str =
    "No verified native Worker checkpoint and reaped provider are available for this exact mode.";
const GAP: &str =
    "An admitted continuation was interrupted before its outcome was confirmed. Review the Worker.";
enum Check {
    Stale,
    Blocked(&'static str),
    Ready(Box<Job>),
}
#[derive(Clone)]
struct Candidate {
    target: String,
    op: String,
    title: String,
}
fn candidates(c: &Connection) -> Db<Vec<Candidate>> {
    c.prepare("SELECT t.target,r.operation_id,w.slice_id
      FROM worker_workspace_targets t JOIN lifecycle_current_workers x USING(build_id,slice_id)
      JOIN lifecycle_worker_attempts w USING(attempt_id,build_id,slice_id,project_id)
      JOIN worker_control k USING(attempt_id) JOIN worker_runs r USING(attempt_id)
      WHERE w.state IN ('interrupted','paused','needs_attention','failed') AND k.intent IS NULL
        AND coalesce(w.error_code,'') NOT IN ('user_cancelled','replaced','retired')
        AND NOT EXISTS(SELECT 1 FROM worker_user_pauses p WHERE p.attempt_id=w.attempt_id)
        AND NOT EXISTS(SELECT 1 FROM worker_runs n WHERE n.attempt_id=w.attempt_id AND n.generation>r.generation)
      ORDER BY t.target")?.query_map([],|r|Ok(Candidate{target:r.get(0)?,op:r.get(1)?,title:r.get(2)?}))?.collect()
}
fn effects(c: &Connection, id: &str, op: &str, timeout: bool) -> Db<bool> {
    for (t, sql, key) in [
        (
            "codemode_runs",
            "SELECT EXISTS(SELECT 1 FROM codemode_runs WHERE scope='worker' AND turn_id=?)",
            op,
        ),
        (
            "codemode_pending_approvals",
            "SELECT EXISTS(SELECT 1 FROM codemode_pending_approvals WHERE scope='worker' AND turn_id=?)",
            op,
        ),
        (
            "toolkit_receipts",
            "SELECT EXISTS(SELECT 1 FROM toolkit_receipts WHERE operation_id=?)",
            op,
        ),
        (
            "toolkit_worker_reports",
            "SELECT EXISTS(SELECT 1 FROM toolkit_worker_reports WHERE operation_id=?)",
            op,
        ),
        (
            "toolkit_worker_todos",
            "SELECT EXISTS(SELECT 1 FROM toolkit_worker_todos WHERE operation_id=?)",
            op,
        ),
        (
            "toolkit_leader_turns",
            "SELECT EXISTS(SELECT 1 FROM toolkit_leader_turns WHERE source_operation=?)",
            op,
        ),
        (
            "worker_action_receipts",
            "SELECT EXISTS(SELECT 1 FROM worker_action_receipts WHERE operation_id=?)",
            op,
        ),
        (
            "worker_activity_tools",
            "SELECT EXISTS(SELECT 1 FROM worker_activity_tools WHERE operation_id=?)",
            op,
        ),
        (
            "worker_action_requests",
            "SELECT EXISTS(SELECT 1 FROM worker_action_requests WHERE operation_id=?)",
            op,
        ),
        (
            "worker_chat_attempts",
            "SELECT EXISTS(SELECT 1 FROM worker_chat_attempts WHERE attempt_id=?)",
            id,
        ),
        (
            "worker_permissions",
            "SELECT EXISTS(SELECT 1 FROM worker_permissions WHERE attempt_id=?)",
            id,
        ),
    ] {
        // A timed-out Worker successor must match every completed script to a
        // settled result in the native transcript before the grant can open.
        if timeout && t == "codemode_runs" {
            continue;
        }
        if timeout && t == "worker_activity_tools" && table(c, t)? {
            if c.query_row(
                "SELECT EXISTS(SELECT 1 FROM worker_activity_tools
                 WHERE operation_id=? AND status!='completed')",
                [key],
                |r| r.get::<_, bool>(0),
            )? {
                return Ok(true);
            }
            continue;
        }
        if table(c, t)? && c.query_row(sql, [key], |r| r.get::<_, bool>(0))? {
            return Ok(true);
        }
    }
    Ok(false)
}
// Pure database reads. Reconstructed from existing durable owner rows, never from request paths.
// A standalone pre-Wave operation without a strong seal remains visible but blocked.
fn check(c: &Connection, root: &Path, target: &str, prior: &str, next: &str) -> Db<Check> {
    let row=c.query_row("SELECT x.attempt_id,x.build_id,x.slice_id,x.project_id,b.mission_id,w.version,r.generation,
        w.base_commit,w.branch,w.path,w.directory_id,w.permission_mode,w.state,w.error_code,k.safe,k.checkpoint,k.permission_id,
        r.dispatch,r.process_group,r.reaped,r.output,s.phase,s.round,s.version,s.resume_required,s.blocker,s.review_id
      FROM worker_workspace_targets t JOIN lifecycle_current_workers x USING(build_id,slice_id)
      JOIN lifecycle_worker_attempts w USING(attempt_id,build_id,slice_id,project_id)
      JOIN slice_attempts a USING(attempt_id,build_id,slice_id,project_id,branch,base_commit,path,directory_id)
      JOIN worker_control k USING(attempt_id) JOIN worker_runs r USING(attempt_id)
      JOIN build_authorizations b USING(build_id) JOIN lifecycle_state s USING(build_id)
      WHERE t.target=? AND r.operation_id=? AND k.intent IS NULL AND a.state='prepared'
       AND NOT EXISTS(SELECT 1 FROM worker_user_pauses u WHERE u.attempt_id=x.attempt_id)
       AND NOT EXISTS(SELECT 1 FROM worker_runs n WHERE n.attempt_id=x.attempt_id AND n.generation>r.generation)
       AND NOT EXISTS(SELECT 1 FROM lifecycle_integrations i WHERE i.build_id=x.build_id AND i.slice_id=x.slice_id)
       AND NOT EXISTS(SELECT 1 FROM lifecycle_completed_attempts p WHERE p.attempt_id=x.attempt_id)",
       params![target,prior],|r| Ok((
        (r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?),
        (r.get::<_,u64>(5)?,r.get::<_,u64>(6)?,r.get::<_,String>(7)?,r.get::<_,String>(8)?,r.get::<_,String>(9)?,r.get::<_,String>(10)?,r.get::<_,String>(11)?),
        (r.get::<_,String>(12)?,r.get::<_,Option<String>>(13)?,r.get::<_,bool>(14)?,r.get::<_,Option<String>>(15)?,r.get::<_,Option<String>>(16)?,r.get::<_,String>(17)?,r.get::<_,Option<i64>>(18)?,r.get::<_,bool>(19)?,r.get::<_,String>(20)?),
        (r.get::<_,String>(21)?,r.get::<_,u32>(22)?,r.get::<_,u64>(23)?,r.get::<_,bool>(24)?,r.get::<_,Option<String>>(25)?,r.get::<_,Option<String>>(26)?)
       ))).optional()?;
    let Some((
        (id, build, slice, project, mission),
        (v, g, pin, branch, path, directory, mode),
        (state, code, safe, checkpoint, permission, dispatch, pid, reaped, output),
        (phase, round, version, parked, blocker, review),
    )) = row
    else {
        return Ok(Check::Stale);
    };
    if !matches!(
        state.as_str(),
        "interrupted" | "paused" | "needs_attention" | "failed"
    ) || v != g.saturating_add(1)
    {
        return Ok(Check::Stale);
    }
    if c.query_row(
        "SELECT EXISTS(SELECT 1 FROM worker_workspace_claims WHERE successor=?)",
        [prior],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(Check::Blocked(GAP));
    }
    let seal=c.query_row("SELECT authority,round,phase_version,offered FROM worker_workspace_seals WHERE operation_id=?",[prior],
        |r|Ok((r.get::<_,String>(0)?,r.get::<_,u32>(1)?,r.get::<_,u64>(2)?,r.get::<_,bool>(3)?))).optional()?;
    let Some((seal, old_round, old_version, offered)) = seal else {
        return Ok(Check::Blocked(
            "This historical Worker has no frozen dispatch seal.",
        ));
    };
    if phase != "build"
        || blocker.is_some()
        || review.is_some()
        || round != old_round
        || !(version == old_version || (parked && old_version.checked_add(1) == Some(version)))
    {
        return Ok(Check::Blocked(PHASE));
    }
    if !reaped {
        return Ok(Check::Blocked(
            "The prior Worker process has not been proven reaped.",
        ));
    }
    if state != "interrupted" || !safe || checkpoint.is_some() || permission.is_some() {
        return Ok(Check::Blocked(UNSAFE));
    }
    let pristine = code.as_deref() == Some("host_interrupted")
        && !offered
        && dispatch == "not_dispatched"
        && pid.is_none()
        && output.is_empty();
    let timeout = code.as_deref() == Some("runtime_timeout")
        && offered
        && dispatch == "dispatched"
        && pid.is_some();
    if !pristine && !timeout {
        return Ok(Check::Blocked(UNSAFE));
    }
    if effects(c, &id, prior, timeout)? {
        return Ok(Check::Blocked(EFFECT));
    }
    if pristine && c.query_row("SELECT EXISTS(SELECT 1 FROM worker_runs WHERE attempt_id=? AND operation_id!=? AND (dispatch!='not_dispatched' OR reaped=0))",params![id,prior],|r|r.get::<_,bool>(0))? {return Ok(Check::Blocked(UNSAFE));}
    let Some(ledger) = store::authorized(c, &mission)? else {
        return Ok(Check::Blocked(PHASE));
    };
    let Some((decl, selection)) = store::current_selection(c, &mission, &build, &id)? else {
        return Ok(Check::Blocked(PHASE));
    };
    if ledger.build != build
        || !store::dependencies(c, &build, &decl)?
        || mode != store::mode(c, &build)?
        || selection != chat::effective_selection(c, &id)?
        || !crate::agents::runtime_enabled(c, &selection.configuration.agent_id)?
    {
        return Ok(Check::Blocked(AUTH));
    }
    let source: Option<String> = c
        .query_row(
            "SELECT selection FROM worker_operation_models WHERE operation_id=?",
            [prior],
            |r| r.get(0),
        )
        .optional()?;
    if !source
        .map(store::parse::<sakti_protocol::AgentSelection>)
        .transpose()?
        .is_some_and(|s| s == selection)
    {
        return Ok(Check::Blocked(AUTH));
    }
    let run = WorkerRun {
        build: BuildKey {
            mission_id: mission,
            build_id: build.clone(),
            spec_revision: ledger.revision,
        },
        attempt: AttemptKey {
            build_id: build,
            slice_id: slice,
            project_id: project,
            attempt_id: id,
        },
        selection: selection.clone(),
        native_epoch: None,
        data_root: root.into(),
        cwd: path.into(),
        permission_mode: store::parse(format!("\"{mode}\""))?,
        operation_id: next.into(),
        slice: decl,
        specification: store::parse(ledger.specification.clone())?,
        required_skills: String::new(),
        checkpoint: None,
        answer: None,
        follow_up: None,
    };
    let binding = native_resume::binding(c, &run)?;
    if timeout && !binding.as_ref().is_some_and(|b| b.recovers(prior))
        || pristine && binding.is_some()
    {
        return Ok(Check::Blocked(PROOF));
    }
    let job = Job {
        run,
        ledger,
        branch,
        directory,
        pin,
        boundary: None,
        finalize: false,
        generation: v.checked_add(1).ok_or(Error::InvalidQuery)?,
        binding,
        previous_selection: selection,
        phase: (round, version),
        workspace: true,
    };
    if !authority(c, &job).is_ok_and(|value| value == seal) {
        return Ok(Check::Blocked(AUTH));
    }
    Ok(Check::Ready(Box::new(job)))
}

fn member(c: &Connection, r: &str, t: &Target) -> Db<()> {
    if t.scope != "worker"
        || [r, &t.mission_id, &t.attempt_id]
            .iter()
            .any(|s| slices::uuid(s).as_deref() != Some(*s))
    {
        return Err(Error::InvalidQuery);
    }
    let ok=c.query_row("SELECT EXISTS(SELECT 1 FROM workspace_recovery_requests p,json_each(p.targets) j
        WHERE p.request_id=?1 AND json_extract(j.value,'$.scope')='worker' AND json_extract(j.value,'$.mission_id')=?2 AND json_extract(j.value,'$.attempt_id')=?3)",
        params![r,t.mission_id,t.attempt_id],|row|row.get::<_,bool>(0))?;
    if ok { Ok(()) } else { Err(Error::InvalidQuery) }
}
fn receipt(t: &Target, kind: &str, reason: Option<&str>) -> Value {
    json!({"scope":"worker","mission_id":t.mission_id,"attempt_id":t.attempt_id,"outcome":kind,"reason":reason})
}
fn saved(c: &Connection, r: &str, t: &Target) -> Db<Option<Value>> {
    member(c, r, t)?;
    c.query_row("SELECT outcome,reason FROM workspace_recovery_results WHERE request_id=? AND mission_id=? AND attempt_id=?",
        params![r,t.mission_id,t.attempt_id],|row|Ok(receipt(t,&row.get::<_,String>(0)?,row.get::<_,Option<String>>(1)?.as_deref()))).optional()
}
fn admission(c: &Connection, r: &str, t: &Target, job: &Job) -> Db<()> {
    let run = &job.run;
    if c.execute(
        "UPDATE lifecycle_worker_attempts SET state='starting',version=?,error_code=NULL
        WHERE attempt_id=? AND state='interrupted' AND version=?",
        params![job.generation, run.attempt.attempt_id, job.generation - 1],
    )? != 1
    {
        return Err(Error::InvalidQuery);
    }
    c.execute("INSERT INTO worker_runs(operation_id,attempt_id,generation,dispatch) VALUES(?,?,?,'not_dispatched')",
        params![run.operation_id,run.attempt.attempt_id,job.generation])?;
    chat::bind_model(c, run, &job.previous_selection)?;
    capture(c, job)?;
    c.execute("INSERT INTO worker_workspace_claims(prior,successor,target,request_id,round,phase_version) VALUES(?,?,?,?,?,?)",
        params![t.attempt_id,run.operation_id,t.mission_id,r,job.phase.0,job.phase.1])?;
    Ok(())
}

impl Service {
    async fn workspace_check(&self, target: String, prior: String, next: String) -> Db<Check> {
        let root = self.db.0.clone();
        let op = prior.clone();
        let check = self
            .db
            .db(move |db| {
                let tx = db.transaction()?;
                let checked = check(&tx, &root, &target, &prior, &next)?;
                tx.commit()?;
                Ok(checked)
            })
            .await?;
        let Check::Ready(job) = check else {
            return Ok(check);
        };
        let gate = self.native.clone();
        // No SQLite transaction or process permit is held over Git or a provider probe.
        let (_keep, stop) = tokio::sync::watch::channel(false);
        if runtime::check(&job, false, &stop).await.is_err() {
            return Ok(Check::Blocked(
                "The original clean Worker worktree, branch, or commit no longer matches.",
            ));
        }
        if job.binding.is_none() {
            let root = job.run.data_root.clone();
            let physical = op.clone();
            let scope = gate.scope;
            if !tokio::task::spawn_blocking(move || {
                matches!(scope(&root, &physical), Ok(None | Some(true)))
            })
            .await
            .unwrap_or(false)
            {
                return Ok(Check::Blocked(
                    "The previous Worker scope has not been proven empty.",
                ));
            }
        }
        let required = match crate::projects::workflow_skills::load(
            &job.run.data_root,
            vec![job.run.attempt.project_id.clone()],
            crate::projects::workflow_skills::Role::Build,
        )
        .await
        {
            Ok(v) => digest(v.as_bytes()),
            Err(_) => return Ok(Check::Blocked(AUTH)),
        };
        if !self.db.db(move |c| c.query_row("SELECT coalesce(skills,?2)=?3 FROM worker_workspace_seals WHERE operation_id=?1",
            params![op,digest(b""),required],|r|r.get::<_,bool>(0))).await?{return Ok(Check::Blocked(AUTH));}
        if job.binding.is_some() {
            let inspect = job.clone();
            if !tokio::task::spawn_blocking(move || matches!(gate.prepare(&inspect), Ok(Some(_))))
                .await
                .unwrap_or(false)
            {
                return Ok(Check::Blocked(PROOF));
            }
        }
        Ok(Check::Ready(job))
    }

    pub(crate) async fn list_workspace_recovery(&self) -> Result<Vec<Value>, String> {
        let rows = self.db.db(|c| candidates(c)).await.map_err(unavailable)?;
        let mut out = Vec::new();
        for row in rows {
            let next = Uuid::new_v4().to_string();
            let reason = match self
                .workspace_check(row.target.clone(), row.op.clone(), next)
                .await
                .map_err(unavailable)?
            {
                Check::Ready(_) => None,
                Check::Blocked(reason) => Some(reason),
                Check::Stale => continue,
            };
            out.push(json!({"scope":"worker","mission_id":row.target,"attempt_id":row.op,"title":format!("Worker · {}",row.title),
                "state":if reason.is_some(){"blocked"}else{"resumable"},"reason":reason}));
        }
        Ok(out)
    }
    pub(crate) async fn resume_workspace_recovery(
        &self,
        r: String,
        t: Target,
    ) -> Result<Value, String> {
        // The HTTP connection does not own an accepted launch. A server-owned
        // task makes the persisted successor visible to the existing stop-aware pump.
        let owner = self.clone();
        tokio::spawn(async move { owner.workspace_resume(r, t).await })
            .await
            .map_err(|_| "Worker recovery interrupted".to_owned())?
    }
    async fn workspace_resume(&self, r: String, t: Target) -> Result<Value, String> {
        let rt = (r.clone(), t.clone());
        if let Some(existing) = self
            .db
            .db(move |c| saved(c, &rt.0, &rt.1))
            .await
            .map_err(unavailable)?
        {
            return Ok(existing);
        }
        let next = Uuid::new_v4().to_string();
        let observed = self
            .workspace_check(t.mission_id.clone(), t.attempt_id.clone(), next.clone())
            .await
            .map_err(unavailable)?;
        let root = self.db.0.clone();
        let paused = serde_json::to_string(&self.slots.paused())
            .map_err(|_| "Worker capacity unavailable".to_string())?;
        let (record,job)=self.write(move |c|{
            if let Some(existing)=saved(c,&r,&t)? {return Ok((existing,None));}
            let current=check(c,&root,&t.mission_id,&t.attempt_id,&next)?;
            let (kind,reason,job)=match (current,observed){
                (Check::Stale,_)|(_,Check::Stale)=>("stale",Some(STALE),None),
                (Check::Blocked(reason),_)|(_,Check::Blocked(reason))=>("blocked",Some(reason),None),
                (Check::Ready(now),Check::Ready(old)) if now.phase==old.phase && now.generation==old.generation
                  && now.binding==old.binding && now.ledger==old.ledger && now.directory==old.directory
                  && now.pin==old.pin && now.branch==old.branch && now.run.cwd==old.run.cwd
                  && now.run.selection==old.run.selection && now.run.attempt==old.run.attempt => {
                    if c.query_row("SELECT count(*) FROM worker_runs WHERE reaped=0 AND operation_id NOT IN (SELECT value FROM json_each(?))",
                        [paused],|row|row.get::<_,u64>(0))?>=2{return Err(Error::InvalidQuery);}
                    admission(c,&r,&t,&now)?;
                    ("resumed",None,Some(now))
                }
                _=>("stale",Some(STALE),None),
            };
            c.execute("INSERT INTO workspace_recovery_results(request_id,mission_id,attempt_id,outcome,reason) VALUES(?,?,?,?,?)",
                params![r,t.mission_id,t.attempt_id,kind,reason])?;
            Ok((receipt(&t,kind,reason),job))
        }).await.map_err(unavailable)?;
        if let Some(job) = job {
            self.workspace_jobs
                .lock()
                .map_err(|_| "Worker queue unavailable".to_string())?
                .push_back(*job);
        }
        Ok(record)
    }
}
fn unavailable(_: Error) -> String {
    "Worker recovery store or capacity unavailable".into()
}

// Controlled process-death cut: the real scheduler has durably reserved an
// operation, but no provider future was even constructed.
#[cfg(test)]
#[allow(
    dead_code,
    reason = "Only the isolated Worker workspace harness selects this crash cut"
)]
pub(crate) fn reserve_without_launch(c: &mut Connection) -> Db<(String, String)> {
    let tx = crate::db::begin_immediate(c)?;
    let j = store::claim(&tx, true, &[])?.ok_or(Error::InvalidQuery)?;
    tx.commit()?;
    Ok((j.run.attempt.attempt_id, j.run.operation_id))
}
