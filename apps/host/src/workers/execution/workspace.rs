//! Exact-Slice recovery. An address locates a row; it never grants authority.
//! Only a newly committed successor enters this Host's in-memory execution queue.
use super::{
    Service, WorkerRun, chat, handoff, native_resume, runtime,
    store::{self, Job},
};
use crate::{
    db::{self, plan::RecoveryTarget as Target},
    lifecycle_contract::{AttemptKey, BuildKey},
    work_slices::store as slices,
};
use reylo::sqlx::{self, Connection as _, Row as _, SqliteConnection};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;
use uuid::Uuid;

fn invalid_query() -> sqlx::Error {
    sqlx::Error::Protocol("invalid worker workspace query".into())
}

fn to_i64(value: u64) -> sqlx::Result<i64> {
    i64::try_from(value).map_err(|error| sqlx::Error::Encode(Box::new(error)))
}

fn to_u64(value: i64) -> sqlx::Result<u64> {
    u64::try_from(value).map_err(|error| sqlx::Error::Decode(Box::new(error)))
}

async fn table(c: &mut SqliteConnection, t: &str) -> sqlx::Result<bool> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?)")
        .bind(t)
        .fetch_one(c)
        .await
}
pub(super) fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
async fn authority(c: &mut SqliteConnection, j: &Job) -> sqlx::Result<String> {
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
    let assignment = handoff::read_sqlx(&mut *c, &r.attempt.attempt_id)
        .await?
        .ok_or_else(invalid_query)?;
    let audience = if r.is_sequential_builder(c).await? {
        None
    } else {
        Some(r.attempt.project_id.as_str())
    };
    let refs = crate::builds::reference_delivery::approved_sqlx(
        &mut *c,
        &r.build.build_id,
        &r.specification,
        audience,
    )
    .await?;
    let workflow: Option<String> = if table(&mut *c, "project_onboarding").await?
        && audience.is_none()
        && members.len() > 1
    {
        let rows: Vec<(String, Option<String>)> = sqlx::query_as(
            "SELECT m.project_id,json_extract(p.document,'$.workflow')
             FROM build_members m LEFT JOIN project_onboarding p
             ON m.project_id=p.project_id AND json_extract(p.document,'$.state')='done'
             WHERE m.build_id=? ORDER BY m.project_id",
        )
        .bind(&r.build.build_id)
        .fetch_all(c)
        .await?;
        Some(serde_json::to_string(&rows).map_err(|_| invalid_query())?)
    } else if table(&mut *c, "project_onboarding").await? {
        sqlx::query_scalar::<_, Option<String>>(
            "SELECT json_extract(document,'$.workflow') FROM project_onboarding WHERE project_id=? AND json_extract(document,'$.state')='done'",
        )
        .bind(&r.attempt.project_id)
        .fetch_optional(c)
        .await?
        .flatten()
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
    .map_err(|_| invalid_query())?;
    Ok(digest(&bytes))
}
pub(super) async fn capture(c: &mut SqliteConnection, j: &Job) -> sqlx::Result<()> {
    if table(&mut *c, "worker_workspace_seals").await? {
        if handoff::read_sqlx(&mut *c, &j.run.attempt.attempt_id)
            .await?
            .is_none()
        {
            return if j.workspace {
                Err(invalid_query())
            } else {
                Ok(())
            };
        }
        let sealed = match authority(&mut *c, j).await {
            Ok(hash) => hash,
            // A missing/corrupt optional context must not shut down the existing
            // Worker scheduler. The dispatch path retains its own error surface,
            // and the incomplete reservation is never recoverable here.
            Err(_) if !j.workspace => return Ok(()),
            Err(e) => return Err(e),
        };
        sqlx::query(
            "INSERT INTO worker_workspace_seals(operation_id,authority,round,phase_version) VALUES(?,?,?,?)",
        )
        .bind(&j.run.operation_id)
        .bind(sealed)
        .bind(i64::from(j.phase.0))
        .bind(to_i64(j.phase.1)?)
        .execute(c)
        .await?;
    }
    Ok(())
}
pub(super) async fn offer(c: &mut SqliteConnection, j: &Job, skills: &str) -> sqlx::Result<bool> {
    if !table(&mut *c, "worker_workspace_seals").await? {
        return Ok(!j.workspace);
    }
    if !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM worker_workspace_seals WHERE operation_id=?)",
    )
    .bind(&j.run.operation_id)
    .fetch_one(&mut *c)
    .await?
    {
        return Ok(!j.workspace);
    }
    if !store::valid(&mut *c, j, "running").await? {
        return Ok(false);
    }
    let seal = authority(&mut *c, j).await?;
    // New opted-in successor must retain the original proven instructions.
    Ok(sqlx::query(
        "UPDATE worker_workspace_seals SET offered=1,skills=?2 WHERE operation_id=?1 AND offered=0 AND authority=?3
         AND NOT EXISTS (SELECT 1 FROM worker_workspace_claims x JOIN worker_workspace_seals p ON p.operation_id=x.prior
           WHERE x.successor=?1 AND coalesce(p.skills,?4)!=?2)",
    )
    .bind(&j.run.operation_id)
    .bind(skills)
    .bind(seal)
    .bind(digest(b""))
    .execute(c)
    .await?
    .rows_affected()
        == 1)
}
async fn parked_operation(c: &mut SqliteConnection, r: &WorkerRun) -> sqlx::Result<bool> {
    if !table(&mut *c, "worker_workspace_claims").await? {
        return Ok(false);
    }
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM worker_workspace_claims q
         JOIN worker_workspace_targets t USING(target) JOIN lifecycle_state s ON s.build_id=t.build_id
         JOIN worker_runs n ON n.operation_id=q.successor
         JOIN lifecycle_current_workers x ON x.attempt_id=n.attempt_id AND x.build_id=t.build_id AND x.slice_id=t.slice_id
         JOIN workspace_recovery_results a ON a.request_id=q.request_id AND a.mission_id=q.target AND a.attempt_id=q.prior AND a.outcome='resumed'
         WHERE q.successor=? AND n.attempt_id=? AND x.build_id=? AND x.slice_id=? AND x.project_id=?
           AND q.round=s.round AND q.phase_version=s.version AND s.phase='build' AND s.blocker IS NULL AND s.review_id IS NULL)",
    )
    .bind(&r.operation_id)
    .bind(&r.attempt.attempt_id)
    .bind(&r.build.build_id)
    .bind(&r.slice.id)
    .bind(&r.slice.project_id)
    .fetch_one(c)
    .await
}
// A claimed physical operation may never fall back to Mission-wide authority.
pub(crate) async fn dispatch_phase_sqlx(
    c: &mut SqliteConnection,
    r: &WorkerRun,
) -> sqlx::Result<bool> {
    if table(&mut *c, "worker_workspace_claims").await?
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM worker_workspace_claims WHERE successor=?)",
        )
        .bind(&r.operation_id)
        .fetch_one(&mut *c)
        .await?
    {
        if !parked_operation(&mut *c, r).await?
            || !crate::agents::plan_runtime_enabled(&mut *c, &r.selection.configuration.agent_id)
                .await?
        {
            return Ok(false);
        }
        let Some(ledger) = store::authorized(&mut *c, &r.build.mission_id).await? else {
            return Ok(false);
        };
        let Some((branch, pin, directory, generation, round, version)) =
            sqlx::query_as::<_, (String, String, String, i64, u32, i64)>(
                "SELECT w.branch,w.base_commit,w.directory_id,n.generation,q.round,q.phase_version
                 FROM worker_workspace_claims q JOIN worker_runs n ON n.operation_id=q.successor
                 JOIN lifecycle_worker_attempts w USING(attempt_id) WHERE q.successor=?",
            )
            .bind(&r.operation_id)
            .fetch_optional(&mut *c)
            .await?
        else {
            return Ok(false);
        };
        let job = Job {
            run: r.clone(),
            ledger,
            branch,
            pin,
            directory,
            generation: to_u64(generation)?,
            phase: (round, to_u64(version)?),
            workspace: true,
            previous_selection: r.selection.clone(),
            boundary: None,
            finalize: false,
            binding: None,
        };
        return store::valid(c, &job, "running").await;
    }
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM lifecycle_state WHERE build_id=? AND phase='build' AND resume_required=0)",
    )
    .bind(&r.build.build_id)
    .fetch_one(c)
    .await
}

pub(super) async fn running_authority(c: &mut SqliteConnection, j: &Job) -> sqlx::Result<bool> {
    let Ok(seal) = authority(&mut *c, j).await else {
        return Ok(false);
    };
    Ok(parked_operation(&mut *c, &j.run).await?
        && sqlx::query_scalar::<_, bool>(
            "SELECT authority=?2 FROM worker_workspace_seals WHERE operation_id=?1",
        )
        .bind(&j.run.operation_id)
        .bind(seal)
        .fetch_optional(c)
        .await?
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
async fn candidates(c: &mut SqliteConnection) -> sqlx::Result<Vec<Candidate>> {
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT t.target,r.operation_id,w.slice_id
         FROM worker_workspace_targets t JOIN lifecycle_current_workers x USING(build_id,slice_id)
         JOIN lifecycle_worker_attempts w USING(attempt_id,build_id,slice_id,project_id)
         JOIN worker_control k USING(attempt_id) JOIN worker_runs r USING(attempt_id)
         WHERE w.state IN ('interrupted','paused','needs_attention','failed') AND k.intent IS NULL
           AND coalesce(w.error_code,'') NOT IN ('user_cancelled','replaced','retired')
           AND NOT EXISTS(SELECT 1 FROM worker_user_pauses p WHERE p.attempt_id=w.attempt_id)
           AND NOT EXISTS(SELECT 1 FROM worker_runs n WHERE n.attempt_id=w.attempt_id AND n.generation>r.generation)
         ORDER BY t.target",
    )
    .fetch_all(c)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(target, op, title)| Candidate { target, op, title })
        .collect())
}
async fn effects(
    c: &mut SqliteConnection,
    id: &str,
    op: &str,
    timeout: bool,
) -> sqlx::Result<bool> {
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
        if timeout && t == "worker_activity_tools" && table(&mut *c, t).await? {
            if sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM worker_activity_tools
                 WHERE operation_id=? AND status!='completed')",
            )
            .bind(key)
            .fetch_one(&mut *c)
            .await?
            {
                return Ok(true);
            }
            continue;
        }
        if table(&mut *c, t).await?
            && sqlx::query_scalar::<_, bool>(sql)
                .bind(key)
                .fetch_one(&mut *c)
                .await?
        {
            return Ok(true);
        }
    }
    Ok(false)
}
// Pure database reads. Reconstructed from existing durable owner rows, never from request paths.
// A standalone pre-Wave operation without a strong seal remains visible but blocked.
async fn check(
    c: &mut SqliteConnection,
    root: &Path,
    target: &str,
    prior: &str,
    next: &str,
) -> sqlx::Result<Check> {
    let row = sqlx::query(
        "SELECT x.attempt_id,x.build_id,x.slice_id,x.project_id,b.mission_id,w.version,r.generation,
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
    )
    .bind(target)
    .bind(prior)
    .fetch_optional(&mut *c)
    .await?;
    let Some(row) = row else {
        return Ok(Check::Stale);
    };
    let id: String = row.try_get(0)?;
    let build: String = row.try_get(1)?;
    let slice: String = row.try_get(2)?;
    let project: String = row.try_get(3)?;
    let mission: String = row.try_get(4)?;
    let v = to_u64(row.try_get(5)?)?;
    let g = to_u64(row.try_get(6)?)?;
    let pin: String = row.try_get(7)?;
    let branch: String = row.try_get(8)?;
    let path: String = row.try_get(9)?;
    let directory: String = row.try_get(10)?;
    let mode: String = row.try_get(11)?;
    let state: String = row.try_get(12)?;
    let code: Option<String> = row.try_get(13)?;
    let safe: bool = row.try_get(14)?;
    let checkpoint: Option<String> = row.try_get(15)?;
    let permission: Option<String> = row.try_get(16)?;
    let dispatch: String = row.try_get(17)?;
    let pid: Option<i64> = row.try_get(18)?;
    let reaped: bool = row.try_get(19)?;
    let output: String = row.try_get(20)?;
    let phase: String = row.try_get(21)?;
    let round: u32 = row.try_get(22)?;
    let version = to_u64(row.try_get(23)?)?;
    let parked: bool = row.try_get(24)?;
    let blocker: Option<String> = row.try_get(25)?;
    let review: Option<String> = row.try_get(26)?;
    if !matches!(
        state.as_str(),
        "interrupted" | "paused" | "needs_attention" | "failed"
    ) || v != g.saturating_add(1)
    {
        return Ok(Check::Stale);
    }
    if sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM worker_workspace_claims WHERE successor=?)",
    )
    .bind(prior)
    .fetch_one(&mut *c)
    .await?
    {
        return Ok(Check::Blocked(GAP));
    }
    let seal: Option<(String, u32, i64, bool)> = sqlx::query_as(
        "SELECT authority,round,phase_version,offered FROM worker_workspace_seals WHERE operation_id=?",
    )
    .bind(prior)
    .fetch_optional(&mut *c)
    .await?;
    let Some((seal, old_round, old_version, offered)) = seal else {
        return Ok(Check::Blocked(
            "This historical Worker has no frozen dispatch seal.",
        ));
    };
    let old_version = to_u64(old_version)?;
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
    if effects(&mut *c, &id, prior, timeout).await? {
        return Ok(Check::Blocked(EFFECT));
    }
    if pristine
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM worker_runs WHERE attempt_id=? AND operation_id!=? AND (dispatch!='not_dispatched' OR reaped=0))",
        )
        .bind(&id)
        .bind(prior)
        .fetch_one(&mut *c)
        .await?
    {
        return Ok(Check::Blocked(UNSAFE));
    }
    let Some(ledger) = store::authorized(&mut *c, &mission).await? else {
        return Ok(Check::Blocked(PHASE));
    };
    let Some((decl, selection)) = store::current_selection(&mut *c, &mission, &build, &id).await?
    else {
        return Ok(Check::Blocked(PHASE));
    };
    if ledger.build != build
        || !store::dependencies(&mut *c, &build, &decl).await?
        || mode != store::mode(&mut *c, &build).await?
        || selection != chat::effective_selection(&mut *c, &id).await?
        || !crate::agents::plan_runtime_enabled(&mut *c, &selection.configuration.agent_id).await?
    {
        return Ok(Check::Blocked(AUTH));
    }
    let source: Option<String> =
        sqlx::query_scalar("SELECT selection FROM worker_operation_models WHERE operation_id=?")
            .bind(prior)
            .fetch_optional(&mut *c)
            .await?;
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
    let binding = native_resume::binding(&mut *c, &run).await?;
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
        generation: v.checked_add(1).ok_or_else(invalid_query)?,
        binding,
        previous_selection: selection,
        phase: (round, version),
        workspace: true,
    };
    if !authority(c, &job).await.is_ok_and(|value| value == seal) {
        return Ok(Check::Blocked(AUTH));
    }
    Ok(Check::Ready(Box::new(job)))
}

async fn member(c: &mut SqliteConnection, r: &str, t: &Target) -> sqlx::Result<()> {
    if t.scope != "worker"
        || [r, &t.mission_id, &t.attempt_id]
            .iter()
            .any(|s| slices::uuid(s).as_deref() != Some(*s))
    {
        return Err(invalid_query());
    }
    let ok: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workspace_recovery_requests p,json_each(p.targets) j
         WHERE p.request_id=?1 AND json_extract(j.value,'$.scope')='worker' AND json_extract(j.value,'$.mission_id')=?2 AND json_extract(j.value,'$.attempt_id')=?3)",
    )
    .bind(r)
    .bind(&t.mission_id)
    .bind(&t.attempt_id)
    .fetch_one(c)
    .await?;
    if ok { Ok(()) } else { Err(invalid_query()) }
}
fn receipt(t: &Target, kind: &str, reason: Option<&str>) -> Value {
    json!({"scope":"worker","mission_id":t.mission_id,"attempt_id":t.attempt_id,"outcome":kind,"reason":reason})
}
async fn saved(c: &mut SqliteConnection, r: &str, t: &Target) -> sqlx::Result<Option<Value>> {
    member(&mut *c, r, t).await?;
    let row: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT outcome,reason FROM workspace_recovery_results WHERE request_id=? AND mission_id=? AND attempt_id=?",
    )
    .bind(r)
    .bind(&t.mission_id)
    .bind(&t.attempt_id)
    .fetch_optional(c)
    .await?;
    Ok(row.map(|(outcome, reason)| receipt(t, &outcome, reason.as_deref())))
}
async fn admission(c: &mut SqliteConnection, r: &str, t: &Target, job: &Job) -> sqlx::Result<()> {
    let run = &job.run;
    if sqlx::query(
        "UPDATE lifecycle_worker_attempts SET state='starting',version=?,error_code=NULL
         WHERE attempt_id=? AND state='interrupted' AND version=?",
    )
    .bind(to_i64(job.generation)?)
    .bind(&run.attempt.attempt_id)
    .bind(to_i64(job.generation - 1)?)
    .execute(&mut *c)
    .await?
    .rows_affected()
        != 1
    {
        return Err(invalid_query());
    }
    sqlx::query(
        "INSERT INTO worker_runs(operation_id,attempt_id,generation,dispatch) VALUES(?,?,?,'not_dispatched')",
    )
    .bind(&run.operation_id)
    .bind(&run.attempt.attempt_id)
    .bind(to_i64(job.generation)?)
    .execute(&mut *c)
    .await?;
    chat::bind_model(&mut *c, run, &job.previous_selection).await?;
    capture(&mut *c, job).await?;
    sqlx::query(
        "INSERT INTO worker_workspace_claims(prior,successor,target,request_id,round,phase_version) VALUES(?,?,?,?,?,?)",
    )
    .bind(&t.attempt_id)
    .bind(&run.operation_id)
    .bind(&t.mission_id)
    .bind(r)
    .bind(i64::from(job.phase.0))
    .bind(to_i64(job.phase.1)?)
    .execute(c)
    .await?;
    Ok(())
}

impl Service {
    async fn workspace_check(
        &self,
        target: String,
        prior: String,
        next: String,
    ) -> sqlx::Result<Check> {
        let root = self.db.0.clone();
        let op = prior.clone();
        let check = {
            let mut db = self.db.connect(db::Policy::Worker).await?;
            let mut tx = db.begin().await?;
            let checked = check(&mut tx, &root, &target, &prior, &next).await?;
            tx.commit().await?;
            checked
        };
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
        let projects = {
            let mut conn = self.db.connect(db::Policy::Worker).await?;
            job.run.workflow_projects(&mut conn).await?
        };
        let required = match crate::projects::workflow_skills::load(
            &job.run.data_root,
            projects,
            crate::projects::workflow_skills::Role::Build,
        )
        .await
        {
            Ok(v) => digest(v.as_bytes()),
            Err(_) => return Ok(Check::Blocked(AUTH)),
        };
        let skills_ok: bool = {
            let mut c = self.db.connect(db::Policy::Worker).await?;
            sqlx::query_scalar(
                "SELECT coalesce(skills,?2)=?3 FROM worker_workspace_seals WHERE operation_id=?1",
            )
            .bind(&op)
            .bind(digest(b""))
            .bind(required)
            .fetch_one(&mut c)
            .await?
        };
        if !skills_ok {
            return Ok(Check::Blocked(AUTH));
        }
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
        let rows = async {
            let mut c = self.db.connect(db::Policy::Worker).await?;
            candidates(&mut c).await
        }
        .await
        .map_err(unavailable)?;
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
        let existing = async {
            let mut c = self.db.connect(db::Policy::Worker).await?;
            saved(&mut c, &r, &t).await
        }
        .await
        .map_err(unavailable)?;
        if let Some(existing) = existing {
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
        let (record, job) = self
            .write(async move |c| {
                if let Some(existing) = saved(&mut *c, &r, &t).await? {
                    return Ok((existing, None));
                }
                let current = check(&mut *c, &root, &t.mission_id, &t.attempt_id, &next).await?;
                let (kind, reason, job) = match (current, observed) {
                    (Check::Stale, _) | (_, Check::Stale) => ("stale", Some(STALE), None),
                    (Check::Blocked(reason), _) | (_, Check::Blocked(reason)) => {
                        ("blocked", Some(reason), None)
                    }
                    (Check::Ready(now), Check::Ready(old))
                        if now.phase == old.phase
                            && now.generation == old.generation
                            && now.binding == old.binding
                            && now.ledger == old.ledger
                            && now.directory == old.directory
                            && now.pin == old.pin
                            && now.branch == old.branch
                            && now.run.cwd == old.run.cwd
                            && now.run.selection == old.run.selection
                            && now.run.attempt == old.run.attempt =>
                    {
                        let active: i64 = sqlx::query_scalar(
                            "SELECT count(*) FROM worker_runs WHERE reaped=0 AND operation_id NOT IN (SELECT value FROM json_each(?))",
                        )
                        .bind(paused)
                        .fetch_one(&mut *c)
                        .await?;
                        if to_u64(active)? >= 2 {
                            return Err(invalid_query());
                        }
                        admission(&mut *c, &r, &t, &now).await?;
                        ("resumed", None, Some(now))
                    }
                    _ => ("stale", Some(STALE), None),
                };
                sqlx::query(
                    "INSERT INTO workspace_recovery_results(request_id,mission_id,attempt_id,outcome,reason) VALUES(?,?,?,?,?)",
                )
                .bind(&r)
                .bind(&t.mission_id)
                .bind(&t.attempt_id)
                .bind(kind)
                .bind(reason)
                .execute(c)
                .await?;
                Ok((receipt(&t, kind, reason), job))
            })
            .await
            .map_err(unavailable)?;
        if let Some(job) = job {
            self.workspace_jobs
                .lock()
                .map_err(|_| "Worker queue unavailable".to_string())?
                .push_back(*job);
        }
        Ok(record)
    }
}
fn unavailable(_: sqlx::Error) -> String {
    "Worker recovery store or capacity unavailable".into()
}

// Controlled process-death cut: the real scheduler has durably reserved an
// operation, but no provider future was even constructed.
#[cfg(test)]
#[allow(
    dead_code,
    reason = "Only the isolated Worker workspace harness selects this crash cut"
)]
pub(crate) async fn reserve_without_launch_sqlx(file: &Path) -> sqlx::Result<(String, String)> {
    let j = db::write_sqlite(file, db::Policy::Worker, async move |db| {
        store::claim(db, true, &[]).await
    })
    .await?
    .ok_or_else(invalid_query)?;
    Ok((j.run.attempt.attempt_id, j.run.operation_id))
}
