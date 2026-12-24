//! All state changes run inside BEGIN IMMEDIATE. No guard spans Git or a provider call.
use super::{Answer, PermissionProof, WorkerRun, chat, native_resume, restricted};
use crate::{
    builds::git,
    lifecycle_contract::{AttemptKey, BuildKey, PermissionMode, SliceDeclaration, resolve_worker},
    work_slices::{
        claims,
        store::{self as slices, Ledger, Lookup},
    },
};
use reylo::sqlx::{self, Row as _, SqliteConnection};
use sakti_protocol::{AgentConfiguration, AgentSelection, ProposalProject, SpecificationRevision};
use serde::de::DeserializeOwned;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use uuid::Uuid;

fn invalid_query() -> sqlx::Error {
    sqlx::Error::Protocol("invalid worker store query".into())
}

fn to_i64(value: u64) -> sqlx::Result<i64> {
    i64::try_from(value).map_err(|error| sqlx::Error::Encode(Box::new(error)))
}

fn to_u64(value: i64) -> sqlx::Result<u64> {
    u64::try_from(value).map_err(|error| sqlx::Error::Decode(Box::new(error)))
}

fn to_usize(value: i64) -> sqlx::Result<usize> {
    usize::try_from(value).map_err(|error| sqlx::Error::Decode(Box::new(error)))
}

// Matches claims::promote_sqlx (private in missions/work_slices/claims.rs).
async fn promote_sqlx(db: &mut SqliteConnection, target: &claims::Candidate) -> sqlx::Result<()> {
    let id = target.prior.as_ref().ok_or_else(invalid_query)?;
    if !target.resume
        || sqlx::query(
            "UPDATE worker_control SET intent=NULL WHERE attempt_id=? AND intent='resume' AND safe=1",
        )
        .bind(id)
        .execute(&mut *db)
        .await?
        .rows_affected()
            != 1
        || sqlx::query(
            "UPDATE lifecycle_worker_attempts SET state='prepared',version=version+1,error_code=NULL
         WHERE attempt_id=? AND state IN ('paused','waiting_permission','interrupted')",
        )
        .bind(id)
        .execute(&mut *db)
        .await?
        .rows_affected()
            != 1
        || sqlx::query("UPDATE slice_cursor SET last_mission=? WHERE singleton=1")
            .bind(&target.ledger.mission)
            .execute(&mut *db)
            .await?
            .rows_affected()
            != 1
    {
        return Err(invalid_query());
    }
    Ok(())
}

pub(super) fn parse<T: DeserializeOwned>(raw: String) -> sqlx::Result<T> {
    serde_json::from_str(&raw).map_err(|_| invalid_query())
}

pub(super) fn mode_name(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::AskForApproval => "ask_for_approval",
        PermissionMode::AcceptEdits => "accept_edits",
        PermissionMode::FullAccess => "full_access",
    }
}

pub(super) async fn mode(c: &mut SqliteConnection, build: &str) -> sqlx::Result<String> {
    let selected = sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT b.mission_id,w.mode FROM build_authorizations b
         LEFT JOIN worker_modes w USING(build_id) WHERE b.build_id=?",
    )
    .bind(build)
    .fetch_optional(&mut *c)
    .await?;
    let Some((mission, mode)) = selected else {
        return Ok("full_access".into());
    };
    match mode {
        Some(mode) => Ok(mode),
        None => Ok(
            crate::db::mission_permissions::effective_mode_sqlx(c, &mission)
                .await?
                .unwrap_or_else(|| "full_access".into()),
        ),
    }
}

pub(super) async fn mission(c: &mut SqliteConnection, mid: &str) -> sqlx::Result<bool> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM mission_approvals WHERE mission_id=?)")
        .bind(mid)
        .fetch_one(c)
        .await
}

// Ready Build, exact approved content and current Project registrations. Re-run inside
// dispatch and completion transactions; never trust the folder path from a prompt.
pub(super) async fn authorized(
    c: &mut SqliteConnection,
    mid: &str,
) -> sqlx::Result<Option<Ledger>> {
    let Some(build) = sqlx::query_scalar::<_, String>(
        "SELECT build_id FROM build_authorizations WHERE mission_id=?",
    )
    .bind(mid)
    .fetch_optional(&mut *c)
    .await?
    else {
        return Ok(None);
    };
    let Some(ledger) = slices::ledger_sqlx(&mut *c, &build).await? else {
        return Ok(None);
    };
    let spec: SpecificationRevision = parse(ledger.specification.clone())?;
    let approved: Option<(String, Option<String>, String)> = sqlx::query_as(
        "SELECT origin,source_turn_id,content FROM specify_revisions JOIN specify_approvals
         USING(mission_id,revision) WHERE mission_id=? AND revision=?",
    )
    .bind(mid)
    .bind(i64::from(ledger.revision))
    .fetch_optional(&mut *c)
    .await?;
    let Some((origin, source, content)) = approved else {
        return Ok(None);
    };
    if spec.mission_id != mid
        || spec.revision != ledger.revision
        || serde_json::to_value(spec.origin).ok() != Some(serde_json::Value::String(origin))
        || spec.source_turn_id != source
        || spec.content != parse::<sakti_protocol::SpecificationContent>(content)?
    {
        return Ok(None);
    }
    for member in &ledger.members {
        let Some((project, root, common)) = sqlx::query_as::<_, (String, String, String)>(
            "SELECT m.project_json,p.root_path,p.common_dir FROM mission_members m
             JOIN projects p USING(project_id) WHERE m.mission_id=? AND m.project_id=?",
        )
        .bind(mid)
        .bind(&member.id)
        .fetch_optional(&mut *c)
        .await?
        else {
            return Ok(None);
        };
        let project: ProposalProject = parse(project)?;
        let location: git::Location = parse(member.location.clone())?;
        if project.project_id != member.id
            || project.base_branch != member.base_branch
            || location.root != Path::new(&root)
            || location.common != Path::new(&common)
        {
            return Ok(None);
        }
    }
    Ok(Some(ledger))
}

pub(super) async fn all(c: &mut SqliteConnection) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar(
        "SELECT mission_id FROM mission_approvals JOIN build_authorizations USING(mission_id)
               JOIN slice_generations USING(build_id) WHERE slice_generations.state='ready'
               ORDER BY sequence",
    )
    .fetch_all(c)
    .await
}

pub(super) async fn reconcile(c: &mut SqliteConnection, mid: &str) -> sqlx::Result<Option<Ledger>> {
    let Some(ledger) = authorized(&mut *c, mid).await? else {
        return Ok(None);
    };
    let build = &ledger.build;
    sqlx::query(
        "INSERT OR IGNORE INTO lifecycle_state(build_id,phase,round,version)
               VALUES(?,'build',1,1)",
    )
    .bind(build)
    .execute(&mut *c)
    .await?;
    if !sqlx::query_scalar::<_, bool>("SELECT phase='build' FROM lifecycle_state WHERE build_id=?")
        .bind(build)
        .fetch_one(&mut *c)
        .await?
    {
        return Ok(None);
    }
    let default = mode(&mut *c, build).await?;
    let Lookup::Found(snapshot) = slices::lookup_sqlx(&mut *c, mid).await? else {
        return Ok(None);
    };
    if snapshot.slices.is_empty() {
        return Ok(Some(ledger));
    }
    let (approved_json, approved) = slices::approved_selection_sqlx(&mut *c, mid).await?;
    for item in snapshot.slices {
        if item.retired || !matches!(item.state.as_str(), "prepared" | "needs_attention") {
            continue;
        }
        let slice = item.slice();
        let a = item.attempt.ok_or_else(invalid_query)?;
        if sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM lifecycle_current_workers WHERE build_id=? AND slice_id=?)",
        )
        .bind(build)
        .bind(&slice.id)
        .fetch_one(&mut *c)
        .await?
        {
            continue;
        }
        // Only pre-creation failures can lack a stamp. A sentinel can never pass Git verification.
        sqlx::query(
            "INSERT INTO lifecycle_worker_attempts(attempt_id,build_id,slice_id,project_id,
               base_commit,branch,path,directory_id,state,version,permission_mode,error_code)
             VALUES(?,?,?,?,?,?,?,?,?,1,?,?)",
        )
        .bind(&a.attempt_id)
        .bind(build)
        .bind(&slice.id)
        .bind(&slice.project_id)
        .bind(&a.base_commit)
        .bind(&a.branch)
        .bind(&a.path)
        .bind(a.directory_id.as_deref().unwrap_or("unreserved"))
        .bind(&item.state)
        .bind(&default)
        .bind(a.error_code.as_deref())
        .execute(&mut *c)
        .await?;
        sqlx::query("INSERT INTO lifecycle_current_workers VALUES(?,?,?,?)")
            .bind(build)
            .bind(&slice.id)
            .bind(&slice.project_id)
            .bind(&a.attempt_id)
            .execute(&mut *c)
            .await?;
        // This is the only freeze point. Reopening/resuming an existing binding
        // never reserializes it; retries get their own new binding.
        let effective = resolve_worker(slice.worker.as_ref(), &approved);
        let frozen = if slice.worker.is_some() {
            serde_json::to_string(&effective).map_err(|_| invalid_query())?
        } else {
            approved_json.clone()
        };
        sqlx::query("INSERT INTO worker_control(attempt_id,selection_json) VALUES(?,?)")
            .bind(&a.attempt_id)
            .bind(frozen)
            .execute(&mut *c)
            .await?;
    }
    Ok(Some(ledger))
}

pub(super) async fn resume(
    c: &mut SqliteConnection,
    mid: &str,
    request: &str,
) -> sqlx::Result<bool> {
    if !mission(&mut *c, mid).await? {
        return Ok(false);
    }
    if sqlx::query("INSERT OR IGNORE INTO worker_resumes VALUES(?,?)")
        .bind(mid)
        .bind(request)
        .execute(&mut *c)
        .await?
        .rows_affected()
        == 0
    {
        return Ok(true);
    }
    if let Some(ledger) = reconcile(&mut *c, mid).await? {
        // A stop may have raced the confirmed boundary. Surface the saved prompt,
        // but do not treat it as a grant or clear the common gate.
        sqlx::query(
            "UPDATE lifecycle_worker_attempts SET state='waiting_permission',error_code=NULL,
             version=version+1 WHERE state IN ('paused','interrupted') AND build_id=?
             AND attempt_id NOT IN (SELECT attempt_id FROM worker_user_pauses)
             AND attempt_id IN (SELECT k.attempt_id FROM worker_control k
               JOIN worker_permissions p USING(attempt_id,permission_id)
               WHERE k.safe=1 AND k.checkpoint IS NOT NULL AND p.decision IS NULL)",
        )
        .bind(&ledger.build)
        .execute(&mut *c)
        .await?;
        sqlx::query(
            "UPDATE worker_control SET intent='resume' WHERE safe=1 AND intent IS NULL
             AND attempt_id IN (SELECT attempt_id FROM lifecycle_current_workers
               JOIN lifecycle_worker_attempts USING(attempt_id,build_id,slice_id,project_id)
               WHERE build_id=? AND state IN ('paused','interrupted'))
             AND NOT EXISTS (SELECT 1 FROM worker_user_pauses u WHERE u.attempt_id=worker_control.attempt_id)
             AND (permission_id IS NULL OR EXISTS(SELECT 1 FROM worker_permissions p
               WHERE p.permission_id=worker_control.permission_id AND p.decision IS NOT NULL
               AND p.applied_by IS NULL))
             AND NOT EXISTS(SELECT 1 FROM worker_runs r
               WHERE r.attempt_id=worker_control.attempt_id AND r.reaped=0)",
        )
        .bind(&ledger.build)
        .execute(&mut *c)
        .await?;
        if chat::installed(&mut *c).await? {
            chat::release(c, &ledger.build).await?;
        }
    }
    Ok(true)
}

pub(super) async fn resume_user_pause(
    c: &mut SqliteConnection,
    build: &str,
    id: &str,
) -> sqlx::Result<bool> {
    if sqlx::query(
        "UPDATE worker_control SET intent='resume' WHERE attempt_id=?1 AND safe=1
           AND intent IS NULL AND permission_id IS NULL AND checkpoint IS NULL
           AND EXISTS(SELECT 1 FROM worker_user_pauses u WHERE u.attempt_id=?1)
           AND NOT EXISTS(SELECT 1 FROM worker_runs r WHERE r.attempt_id=?1 AND r.reaped=0)
           AND EXISTS(SELECT 1 FROM lifecycle_state WHERE build_id=?2
             AND phase='build' AND resume_required=0)",
    )
    .bind(id)
    .bind(build)
    .execute(&mut *c)
    .await?
    .rows_affected()
        != 1
    {
        return Ok(false);
    }
    sqlx::query("DELETE FROM worker_user_pauses WHERE attempt_id=?")
        .bind(id)
        .execute(&mut *c)
        .await?;
    if chat::installed(&mut *c).await? {
        chat::release_attempt(c, build, Some(id)).await?;
    }
    Ok(true)
}

pub(super) type ScopeEvidence = BTreeMap<String, Option<bool>>;

pub(super) async fn scope_evidence(
    c: &mut SqliteConnection,
    root: &Path,
) -> sqlx::Result<ScopeEvidence> {
    let operations: Vec<String> =
        sqlx::query_scalar("SELECT operation_id FROM worker_runs WHERE reaped=0")
            .fetch_all(c)
            .await?;
    Ok(operations
        .into_iter()
        .map(|operation| {
            let proof = crate::harnesses::worker_scope_proven_empty(root, &operation)
                .unwrap_or(Some(false));
            (operation, proof)
        })
        .collect())
}

pub(super) async fn recover(
    c: &mut SqliteConnection,
    evidence: &ScopeEvidence,
) -> sqlx::Result<()> {
    // Scoped proof overrides even a recycled group. Absence of a scoped
    // receipt alone keeps legacy suspension rules; an unobserved row blocks.
    let cleaned = |op: &str, group: Option<i32>, never_launched: bool| match evidence.get(op) {
        Some(Some(value)) => *value,
        Some(None) => group.map_or(never_launched, super::runtime::gone),
        None => false,
    };
    // The Host lock excludes a live predecessor. A new session cannot own
    // the prior process's blocked call. Never consume even an accepted answer.
    if action_schema(&mut *c).await? {
        sqlx::query(
            "UPDATE worker_action_requests SET disposition='abandoned' WHERE disposition='open'",
        )
        .execute(&mut *c)
        .await?;
    }
    let unconfirmed: Vec<(String, Option<i32>)> = sqlx::query_as(
        "SELECT operation_id,process_group FROM worker_runs WHERE reaped=0
         AND error_code='reap_unconfirmed'",
    )
    .fetch_all(&mut *c)
    .await?;
    for (op, group) in unconfirmed {
        if cleaned(&op, group, false) {
            sqlx::query("UPDATE worker_runs SET reaped=1 WHERE operation_id=?")
                .bind(op)
                .execute(&mut *c)
                .await?;
        }
    }
    let rows = sqlx::query(
        "SELECT w.attempt_id,k.intent,r.operation_id,r.dispatch,r.process_group,k.safe
         FROM lifecycle_worker_attempts w JOIN worker_control k USING(attempt_id)
         JOIN worker_runs r USING(attempt_id)
         WHERE w.state IN ('starting','running','pausing') AND r.reaped=0",
    )
    .fetch_all(&mut *c)
    .await?;
    for row in rows {
        let id: String = row.try_get(0)?;
        let intent: Option<String> = row.try_get(1)?;
        let op: String = row.try_get(2)?;
        let dispatch: String = row.try_get(3)?;
        let group: Option<i32> = row.try_get(4)?;
        let safe: bool = row.try_get(5)?;
        // Never signal a reused process ID. An unproven live group holds its slot.
        let gone = cleaned(&op, group, true);
        let cancelled = intent.as_deref() == Some("cancel");
        let user_pause = user_paused(&mut *c, &id).await?;
        let safe = gone && dispatch == "not_dispatched" && safe && !cancelled;
        let code = if !gone {
            "reap_unconfirmed"
        } else if cancelled {
            "user_cancelled"
        } else if safe {
            "host_interrupted"
        } else {
            "dispatch_uncertain"
        };
        sqlx::query("UPDATE worker_runs SET error_code=?,reaped=? WHERE operation_id=?")
            .bind(code)
            .bind(gone)
            .bind(&op)
            .execute(&mut *c)
            .await?;
        sqlx::query("UPDATE worker_control SET intent=NULL,safe=? WHERE attempt_id=?")
            .bind(safe)
            .bind(&id)
            .execute(&mut *c)
            .await?;
        sqlx::query(
            "UPDATE lifecycle_worker_attempts SET state=?,version=version+1,error_code=?
                   WHERE attempt_id=?",
        )
        .bind(if cancelled {
            "cancelled"
        } else if user_pause && gone {
            "paused"
        } else {
            "interrupted"
        })
        .bind(code)
        .bind(&id)
        .execute(&mut *c)
        .await?;
        if !safe && chat::active(&mut *c, &id).await? {
            let status = if dispatch == "not_dispatched" && gone {
                "undelivered"
            } else {
                "uncertain"
            };
            if user_pause && !cancelled {
                chat::hold(&mut *c, &id, status).await?;
            } else {
                chat::retire(&mut *c, &id, status).await?;
            }
        }
    }
    if chat::installed(&mut *c).await? {
        chat::park(&mut *c).await?;
    }
    if native_resume::timeout_installed(&mut *c).await? {
        // A restart between Resume All and launch must still require Resume All.
        sqlx::query(
            "UPDATE worker_control SET intent=NULL WHERE intent='resume'
             AND attempt_id IN (SELECT d.attempt_id FROM worker_native_dispatches d
               JOIN worker_native_timeout_recoveries t USING(operation_id))",
        )
        .execute(&mut *c)
        .await?;
        sqlx::query(
            "UPDATE lifecycle_worker_attempts AS w SET state='interrupted',
             version=version+1,error_code='runtime_timeout'
             WHERE state='prepared' AND EXISTS (
               SELECT 1 FROM worker_native_dispatches d
               JOIN worker_native_timeout_recoveries t USING(operation_id)
               JOIN worker_control k USING(attempt_id)
               WHERE d.attempt_id=w.attempt_id AND k.safe=1
                 AND NOT EXISTS (SELECT 1 FROM worker_runs r WHERE r.attempt_id=w.attempt_id
                   AND (r.reaped=0 OR (r.generation>d.generation AND r.dispatch!='not_dispatched'))))",
        )
        .execute(c)
        .await?;
    }
    Ok(())
}

async fn user_paused(c: &mut SqliteConnection, id: &str) -> sqlx::Result<bool> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM worker_user_pauses WHERE attempt_id=?)")
        .bind(id)
        .fetch_one(c)
        .await
}

#[derive(Clone)]
pub(super) struct Job {
    pub run: WorkerRun,
    pub ledger: Ledger,
    pub branch: String,
    pub directory: String,
    pub pin: String,
    pub boundary: Option<String>,
    pub finalize: bool,
    pub generation: u64,
    pub binding: Option<native_resume::Binding>,
    pub previous_selection: AgentSelection,
    pub(super) phase: (u32, u64),
    pub(super) workspace: bool,
}

async fn phase(c: &mut SqliteConnection, build: &str) -> sqlx::Result<Option<(u32, u64)>> {
    let row: Option<(u32, i64)> = sqlx::query_as(
        "SELECT round,version FROM lifecycle_state
                 WHERE build_id=? AND phase='build' AND resume_required=0",
    )
    .bind(build)
    .fetch_optional(c)
    .await?;
    row.map(|(round, version)| Ok((round, to_u64(version)?)))
        .transpose()
}

pub(super) async fn dependencies(
    c: &mut SqliteConnection,
    build: &str,
    slice: &SliceDeclaration,
) -> sqlx::Result<bool> {
    for dep in &slice.depends_on {
        if !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM lifecycle_integrations
             JOIN lifecycle_current_workers USING(attempt_id,build_id,slice_id,project_id)
             JOIN lifecycle_worker_attempts USING(attempt_id,build_id,slice_id,project_id)
             WHERE build_id=? AND slice_id=? AND state='completed')",
        )
        .bind(build)
        .bind(dep)
        .fetch_one(&mut *c)
        .await?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) async fn claim(
    c: &mut SqliteConnection,
    slot: bool,
    paused: &[String],
) -> sqlx::Result<Option<Job>> {
    let chats = chat::installed(&mut *c).await?;
    // A sealed, empty boundary owns no process. Two live Workers (or lost
    // reap evidence) must still block every *launch*, not this Git-only CAS.
    let paused_json = serde_json::to_string(paused).map_err(|_| invalid_query())?;
    let active: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM worker_runs WHERE reaped=0 AND operation_id NOT IN (SELECT value FROM json_each(?1))",
    )
    .bind(paused_json)
    .fetch_one(&mut *c)
    .await?;
    let launch = slot && to_usize(active)? < 2;
    if chats {
        chat::sweep(&mut *c).await?;
    }
    if !launch && (!chats || !chat::closing(&mut *c).await?) {
        return Ok(None);
    }
    let mut ledgers = Vec::new();
    for mid in all(&mut *c).await? {
        if let Some(ledger) = reconcile(&mut *c, &mid).await? {
            ledgers.push(ledger);
        }
    }
    // Racing with the v8 pump is safe: the same schedule and immediate writer lock guard both.
    if launch
        && let Some(target) = claims::candidate_sqlx(&mut *c, &BTreeSet::new()).await?
        && target.resume
    {
        promote_sqlx(&mut *c, &target).await?;
    }
    for ledger in ledgers {
        let build = &ledger.build;
        let Some(phase) = phase(&mut *c, build).await? else {
            continue;
        };
        let Lookup::Found(snapshot) = slices::lookup_sqlx(&mut *c, &ledger.mission).await? else {
            continue;
        };
        if snapshot.slices.is_empty() {
            continue;
        }
        let (_, approved) = slices::approved_selection_sqlx(&mut *c, &ledger.mission).await?;
        if !slices::enabled_sqlx(&mut *c, build).await? {
            continue;
        }
        let held = crate::work_slices::adjustment::held_sqlx(&mut *c, build).await?;
        for item in snapshot.slices {
            if item.retired || held.contains(&item.slice().id) {
                continue;
            }
            let slice = item.slice();
            let Some(a) = item.attempt else { continue };
            if item.state != "prepared" || !dependencies(&mut *c, build, &slice).await? {
                continue;
            }
            let Some((version, selection, checkpoint, permission)) =
                sqlx::query_as::<_, (i64, String, Option<String>, Option<String>)>(
                    "SELECT w.version,k.selection_json,k.checkpoint,k.permission_id
                 FROM lifecycle_current_workers x
                 JOIN lifecycle_worker_attempts w USING(attempt_id,build_id,slice_id,project_id)
                 JOIN worker_control k USING(attempt_id)
                 WHERE x.attempt_id=? AND x.build_id=? AND x.slice_id=? AND x.project_id=?
                   AND w.state='prepared' AND k.safe=1 AND k.intent IS NULL
                 AND NOT EXISTS (SELECT 1 FROM worker_user_pauses u WHERE u.attempt_id=w.attempt_id)
                 AND NOT EXISTS (SELECT 1 FROM lifecycle_completed_attempts d
                   WHERE d.attempt_id=w.attempt_id)
                 AND NOT EXISTS (SELECT 1 FROM worker_runs r
                   WHERE r.attempt_id=w.attempt_id AND r.reaped=0)
                 AND NOT EXISTS (SELECT 1 FROM lifecycle_integrations i
                   WHERE i.build_id=w.build_id AND i.slice_id=w.slice_id)",
                )
                .bind(&a.attempt_id)
                .bind(build)
                .bind(&slice.id)
                .bind(&slice.project_id)
                .fetch_optional(&mut *c)
                .await?
            else {
                continue;
            };
            let version = to_u64(version)?;
            let next = if chats {
                let Some(next) = chat::next(&mut *c, &a.attempt_id).await? else {
                    continue;
                };
                next
            } else {
                chat::Next::default()
            };
            if !launch && !next.finalize() {
                continue;
            }
            let original: AgentSelection = parse(selection)?;
            if original != resolve_worker(slice.worker.as_ref(), &approved)
                || !profile_matches(&mut *c, &original).await?
            {
                sqlx::query(
                    "UPDATE lifecycle_worker_attempts SET state='needs_attention',
                       version=version+1,error_code='stale_state'
                     WHERE attempt_id=? AND version=? AND state='prepared'",
                )
                .bind(&a.attempt_id)
                .bind(to_i64(version)?)
                .execute(&mut *c)
                .await?;
                continue;
            }
            let previous = chat::effective_selection(&mut *c, &a.attempt_id).await?;
            let selected_model = match &next.follow_up {
                Some(turn) => chat::requested_selection(&mut *c, turn.message_sequence)
                    .await?
                    .unwrap_or_else(|| original.clone()),
                None => previous.clone(),
            };
            // The v10 fake continuation is not authorization for a real tool.
            if (permission.is_some()
                && (action_schema(&mut *c).await? || mode(&mut *c, build).await? != "full_access"))
                || (next.boundary.is_some() && (checkpoint.is_some() || permission.is_some()))
            {
                sqlx::query("UPDATE worker_control SET safe=0,intent=NULL WHERE attempt_id=?")
                    .bind(&a.attempt_id)
                    .execute(&mut *c)
                    .await?;
                sqlx::query(
                    "UPDATE lifecycle_worker_attempts SET state='needs_attention',
                     version=version+1,error_code='fresh_approval_required' WHERE attempt_id=?",
                )
                .bind(&a.attempt_id)
                .execute(&mut *c)
                .await?;
                continue;
            }
            let answer = match permission {
                Some(permission_id) => {
                    let allow: bool = sqlx::query_scalar(
                        "SELECT decision='allow' FROM worker_permissions WHERE
                          permission_id=? AND attempt_id=? AND decision IS NOT NULL AND applied_by IS NULL",
                    )
                    .bind(&permission_id)
                    .bind(&a.attempt_id)
                    .fetch_one(&mut *c)
                    .await?;
                    Some(Answer {
                        permission_id,
                        allow,
                    })
                }
                None => None,
            };
            let finalize = next.finalize();
            let (generation, operation) = if finalize {
                // Read-only snapshot until the final Git check and publication CAS.
                (version, String::new())
            } else {
                (
                    version.checked_add(1).ok_or_else(invalid_query)?,
                    Uuid::new_v4().to_string(),
                )
            };
            let selected = mode(&mut *c, build).await?;
            let handoff = previous.configuration.agent_id != selected_model.configuration.agent_id
                || (next.follow_up.is_some()
                    && chat::stopped_boundary(&mut *c, &a.attempt_id).await?);
            let native_epoch = if handoff {
                Some(operation.clone())
            } else {
                chat::native_epoch(&mut *c, &a.attempt_id).await?
            };
            let run = WorkerRun {
                build: BuildKey {
                    mission_id: ledger.mission.clone(),
                    build_id: build.clone(),
                    spec_revision: ledger.revision,
                },
                attempt: AttemptKey {
                    attempt_id: a.attempt_id.clone(),
                    build_id: build.clone(),
                    slice_id: slice.id.clone(),
                    project_id: slice.project_id.clone(),
                },
                data_root: PathBuf::new(),
                cwd: PathBuf::from(&a.path),
                selection: selected_model,
                native_epoch,
                specification: parse(ledger.specification.clone())?,
                required_skills: String::new(),
                operation_id: operation,
                permission_mode: parse(format!("\"{selected}\""))?,
                checkpoint,
                answer,
                slice,
                follow_up: next.follow_up,
            };
            if !finalize {
                if sqlx::query(
                    "UPDATE lifecycle_worker_attempts SET state='starting',version=?,
                     permission_mode=?,error_code=NULL WHERE attempt_id=? AND version=? AND state='prepared'",
                )
                .bind(to_i64(generation)?)
                .bind(&selected)
                .bind(&a.attempt_id)
                .bind(to_i64(version)?)
                .execute(&mut *c)
                .await?
                .rows_affected()
                    != 1
                {
                    return Err(invalid_query());
                }
                super::handoff::capture(&mut *c, &run).await?;
                sqlx::query(
                    "INSERT INTO worker_runs(operation_id,attempt_id,generation,dispatch)
                     VALUES(?,?,?,'not_dispatched')",
                )
                .bind(&run.operation_id)
                .bind(&a.attempt_id)
                .bind(to_i64(generation)?)
                .execute(&mut *c)
                .await?;
                chat::bind(&mut *c, &run).await?;
                chat::bind_model(&mut *c, &run, &previous).await?;
            }
            let job = Job {
                binding: native_resume::binding(&mut *c, &run).await?,
                workspace: false,
                previous_selection: previous,
                run,
                ledger: ledger.clone(),
                branch: a.branch,
                pin: a.base_commit,
                boundary: next.boundary,
                finalize,
                directory: a.directory_id.ok_or_else(invalid_query)?,
                generation,
                phase,
            };
            if !finalize {
                super::workspace::capture(&mut *c, &job).await?;
            }
            if finalize && !valid(&mut *c, &job, "prepared").await? {
                continue;
            }
            return Ok(Some(job));
        }
    }
    Ok(None)
}

// The inherited Mission snapshot is immutable. A profile is provenance,
// never permission to use its current configuration instead. Check again
// inside the dispatch CAS as well as at claim time.
async fn profile_matches(
    c: &mut SqliteConnection,
    selection: &AgentSelection,
) -> sqlx::Result<bool> {
    let Some(profile) = &selection.profile_id else {
        return Ok(true);
    };
    let stored: Option<String> =
        sqlx::query_scalar("SELECT configuration FROM agents_profiles WHERE profile_id=?")
            .bind(profile)
            .fetch_optional(c)
            .await?;
    Ok(stored
        .map(parse::<AgentConfiguration>)
        .transpose()?
        .as_ref()
        == Some(&selection.configuration))
}

// In the caller's transaction, bind the graph and its exact reservation to
// the current attempt. Both decision and send/claim paths must re-prove this.
pub(super) async fn current_selection(
    c: &mut SqliteConnection,
    mid: &str,
    build: &str,
    attempt: &str,
) -> sqlx::Result<Option<(SliceDeclaration, AgentSelection)>> {
    let Lookup::Found(graph) = slices::lookup_sqlx(&mut *c, mid).await? else {
        return Ok(None);
    };
    if graph.build_id != build {
        return Ok(None);
    }
    let held = crate::work_slices::adjustment::held_sqlx(&mut *c, build).await?;
    let Some(item) = graph.slices.iter().find(|item| {
        !item.retired
            && !held.contains(&item.slice().id)
            && item.state == "prepared"
            && item
                .attempt
                .as_ref()
                .is_some_and(|a| a.attempt_id == attempt)
    }) else {
        return Ok(None);
    };
    let slice = item.slice();
    let Some(frozen) = sqlx::query_scalar::<_, String>(
        "SELECT k.selection_json FROM lifecycle_current_workers x
         JOIN lifecycle_worker_attempts w USING(attempt_id,build_id,slice_id,project_id)
         JOIN worker_control k USING(attempt_id)
         WHERE x.attempt_id=? AND x.build_id=? AND x.slice_id=? AND x.project_id=?",
    )
    .bind(attempt)
    .bind(build)
    .bind(&slice.id)
    .bind(&slice.project_id)
    .fetch_optional(&mut *c)
    .await?
    else {
        return Ok(None);
    };
    let (_, approved) = slices::approved_selection_sqlx(&mut *c, mid).await?;
    let expected = resolve_worker(slice.worker.as_ref(), &approved);
    Ok(
        (parse::<AgentSelection>(frozen)? == expected && profile_matches(c, &expected).await?)
            .then_some((slice, expected)),
    )
}

pub(super) async fn valid(
    c: &mut SqliteConnection,
    job: &Job,
    expected: &str,
) -> sqlx::Result<bool> {
    let key = &job.run.attempt;
    let effective = mode(&mut *c, &key.build_id).await?;
    let initial = mode_name(job.run.permission_mode);
    let broadened = expected == "running"
        && matches!(
            (initial, effective.as_str()),
            ("ask_for_approval", "accept_edits" | "full_access")
                | ("accept_edits", "full_access")
        )
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='codemode_runs')",
        )
        .fetch_one(&mut *c)
        .await?
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM codemode_runs WHERE scope='worker' AND conversation_id=?1 AND turn_id=?2)",
        )
        .bind(&key.attempt_id)
        .bind(&job.run.operation_id)
        .fetch_one(&mut *c)
        .await?;
    if authorized(&mut *c, &job.ledger.mission).await?.as_ref() != Some(&job.ledger)
        || (if job.workspace {
            !super::workspace::running_authority(&mut *c, job).await? || effective != initial
        } else {
            phase(&mut *c, &key.build_id).await? != Some(job.phase)
        })
        || !dependencies(&mut *c, &key.build_id, &job.run.slice).await?
        || (effective != initial && !broadened)
        || !chat::valid(&mut *c, job).await?
    {
        return Ok(false);
    }
    let Some((declaration, selection)) =
        current_selection(&mut *c, &job.ledger.mission, &key.build_id, &key.attempt_id).await?
    else {
        return Ok(false);
    };
    let execution_selection = if job.finalize {
        chat::effective_selection(&mut *c, &key.attempt_id).await?
    } else {
        let raw: Option<String> = sqlx::query_scalar(
            "SELECT selection FROM worker_operation_models WHERE operation_id=?",
        )
        .bind(&job.run.operation_id)
        .fetch_optional(&mut *c)
        .await?;
        raw.map(parse).transpose()?.unwrap_or(selection)
    };
    if declaration != job.run.slice || execution_selection != job.run.selection {
        return Ok(false);
    }
    // Never turn an orphaned live approval into a fresh prompt or result.
    // During a running turn the action protocol itself owns the pending CAS.
    if job.boundary.is_some()
        && expected != "running"
        && action_schema(&mut *c).await?
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM worker_action_requests
             WHERE attempt_id=? AND disposition='open')",
        )
        .bind(&key.attempt_id)
        .fetch_one(&mut *c)
        .await?
    {
        return Ok(false);
    }
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM lifecycle_worker_attempts w
         JOIN lifecycle_current_workers x USING(attempt_id,build_id,slice_id,project_id)
         JOIN slice_attempts a USING(attempt_id,build_id,slice_id,project_id,base_commit,branch,path,directory_id)
         JOIN worker_control k USING(attempt_id)
         JOIN build_authorizations b USING(build_id)
         JOIN mission_approvals m USING(mission_id)
         WHERE w.attempt_id=? AND w.build_id=? AND w.slice_id=? AND w.project_id=?
           AND w.version=? AND w.state=? AND w.base_commit=? AND w.branch=? AND w.path=?
           AND w.directory_id=? AND w.permission_mode=?
           AND (k.intent IS NULL OR (w.state='pausing' AND k.intent='pause'
             AND EXISTS (SELECT 1 FROM worker_user_pauses u WHERE u.attempt_id=w.attempt_id)))
           AND m.mission_id=? AND a.state='prepared'
           AND (? OR EXISTS (SELECT 1 FROM worker_runs r WHERE r.attempt_id=w.attempt_id
             AND r.operation_id=? AND r.generation=w.version AND r.reaped=0))
           AND NOT EXISTS (SELECT 1 FROM lifecycle_completed_attempts d
             WHERE d.attempt_id=w.attempt_id)
           AND NOT EXISTS (SELECT 1 FROM lifecycle_integrations i
             WHERE i.build_id=w.build_id AND i.slice_id=w.slice_id))",
    )
    .bind(&key.attempt_id)
    .bind(&key.build_id)
    .bind(&key.slice_id)
    .bind(&key.project_id)
    .bind(to_i64(job.generation)?)
    .bind(expected)
    .bind(&job.pin)
    .bind(&job.branch)
    .bind(job.run.cwd.to_str())
    .bind(&job.directory)
    .bind(mode_name(job.run.permission_mode))
    .bind(&job.ledger.mission)
    .bind(job.finalize)
    .bind(&job.run.operation_id)
    .fetch_one(c)
    .await
}

pub(super) async fn begin(c: &mut SqliteConnection, job: &Job) -> sqlx::Result<bool> {
    let id = &job.run.attempt.attempt_id;
    if job.finalize
        || !valid(&mut *c, job, "starting").await?
        || native_resume::binding(&mut *c, &job.run).await? != job.binding
    {
        return Ok(false);
    }
    // Unknown *before* handing anything to the port. A crash cannot imply non-dispatch.
    sqlx::query("UPDATE worker_runs SET dispatch='unknown' WHERE operation_id=?")
        .bind(&job.run.operation_id)
        .execute(&mut *c)
        .await?;
    sqlx::query("UPDATE worker_control SET safe=0 WHERE attempt_id=?")
        .bind(id)
        .execute(&mut *c)
        .await?;
    sqlx::query("UPDATE lifecycle_worker_attempts SET state='running' WHERE attempt_id=?")
        .bind(id)
        .execute(c)
        .await?;
    Ok(true)
}

pub(super) async fn intent(c: &mut SqliteConnection, job: &Job) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar("SELECT intent FROM worker_control WHERE attempt_id=?")
        .bind(&job.run.attempt.attempt_id)
        .fetch_one(c)
        .await
}

#[derive(Default)]
pub(super) struct Exit {
    pub launched: bool,
    pub native: Option<native_resume::Turn>,
    pub sent: bool,
    pub activity_start: Option<u64>,
    pub interrupted: bool,
    pub reap_failed: bool,
    pub error: Option<&'static str>,
    pub result: Option<String>,
    pub stop_boundary: Option<String>,
    pub stop_blocker: Option<&'static str>,
    pub recovery: Option<String>,
    pub parked: Option<String>,
    pub permission: Option<String>,
    pub pending: Option<(PermissionProof, tokio::sync::oneshot::Sender<bool>)>,
}

// Both completion paths use this one immutable receipt. The caller holds
// the writer lock and has just revalidated the observed Git result.
async fn publish(c: &mut SqliteConnection, id: &str, oid: &str) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO lifecycle_completed_attempts VALUES(?,?)")
        .bind(id)
        .bind(oid)
        .execute(c)
        .await?;
    Ok(())
}

async fn has_builder_completion(
    c: &mut SqliteConnection,
    run: &WorkerRun,
    active: bool,
) -> sqlx::Result<bool> {
    if !run.mission_workspace() {
        return Ok(true);
    }
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM toolkit_worker_reports f JOIN worker_runs r USING(operation_id,attempt_id)
         WHERE r.attempt_id=? AND r.dispatch='dispatched' AND r.error_code IS NULL
           AND (r.reaped=1 OR (? AND r.operation_id=?)))",
    )
    .bind(&run.attempt.attempt_id)
    .bind(active)
    .bind(&run.operation_id)
    .fetch_one(c)
    .await
}

pub(super) async fn finalize(
    c: &mut SqliteConnection,
    job: &Job,
    observed: std::result::Result<String, &'static str>,
) -> sqlx::Result<()> {
    let id = &job.run.attempt.attempt_id;
    if !job.finalize || !valid(&mut *c, job, "prepared").await? {
        // A pause, mode switch, restart gate, replacement or another winner
        // invalidates this snapshot. Do not mutate the newer generation.
        return Ok(());
    }
    let error = match observed {
        Ok(oid) if job.boundary.as_ref() == Some(&oid) => {
            if has_builder_completion(&mut *c, &job.run, false).await? {
                publish(&mut *c, id, &oid).await?;
                None
            } else {
                Some("protocol_error")
            }
        }
        Ok(_) => Some("worktree_changed"),
        Err(code) => Some(code),
    };
    if sqlx::query(
        "UPDATE lifecycle_worker_attempts SET state=?,error_code=?,version=version+1
         WHERE attempt_id=? AND version=? AND state='prepared'",
    )
    .bind(if error.is_some() {
        "needs_attention"
    } else {
        "completed"
    })
    .bind(error)
    .bind(id)
    .bind(to_i64(job.generation)?)
    .execute(&mut *c)
    .await?
    .rows_affected()
        != 1
    {
        return Err(invalid_query());
    }
    sqlx::query("UPDATE worker_control SET safe=0 WHERE attempt_id=?")
        .bind(id)
        .execute(&mut *c)
        .await?;
    chat::close(c, id).await
}

// A manual stop also accepts a reply already completed under current authority.
pub(super) async fn finish(
    c: &mut SqliteConnection,
    job: &Job,
    out: &Exit,
) -> sqlx::Result<(&'static str, Option<&'static str>, bool)> {
    let id = &job.run.attempt.attempt_id;
    let op = &job.run.operation_id;
    let control = intent(&mut *c, job).await?;
    let user_pause = user_paused(&mut *c, id).await? && control.as_deref() != Some("cancel");
    super::activity::finish(&mut *c, op).await?;
    let (unanswered, granted) = if action_schema(&mut *c).await? {
        let abandoned = sqlx::query(
            "UPDATE worker_action_requests SET disposition='abandoned'
             WHERE operation_id=? AND disposition='open'",
        )
        .bind(op)
        .execute(&mut *c)
        .await?
        .rows_affected();
        let granted: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM worker_action_receipts
             WHERE operation_id=? AND decision='allow')",
        )
        .bind(op)
        .fetch_one(&mut *c)
        .await?;
        (abandoned > 0, granted)
    } else {
        (false, false)
    };
    let chatting = chat::active(&mut *c, id).await?;
    let recovery = out.recovery.as_ref().zip(out.native.as_ref()).filter(|_| {
        !chatting
            && !out.interrupted
            && !out.reap_failed
            && !unanswered
            && !granted
            && control.is_none()
            && out.error == Some("runtime_timeout")
    });
    let recovery = if recovery.is_some()
        && native_resume::timeout_installed(&mut *c).await?
        && valid(&mut *c, job, "running").await?
    {
        recovery
    } else {
        None
    };
    // A legacy checkpoint is not proof that a dispatched chat can be resent.
    let safe = out.error != Some("reap_unconfirmed")
        && !unanswered
        && !granted
        && (!out.sent || (out.parked.is_some() && job.run.follow_up.is_none()));
    let stopped_clean = out.stop_boundary.as_ref().filter(|_| {
        user_pause
            && !unanswered
            && !granted
            && !out.reap_failed
            && out.error == Some("runtime_cancelled")
    });
    let stopped_clean = if stopped_clean.is_some()
        && valid(&mut *c, job, "pausing").await?
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM worker_runs r
               JOIN worker_native_dispatches d USING(operation_id)
               WHERE r.operation_id=? AND r.dispatch='dispatched')",
        )
        .bind(op)
        .fetch_one(&mut *c)
        .await?
    {
        stopped_clean
    } else {
        None
    };
    let completed_before_stop = !job.workspace
        && user_pause
        && chatting
        && !unanswered
        && !granted
        && !out.reap_failed
        && out.error.is_none()
        && valid(&mut *c, job, "pausing").await?
        && match &out.result {
            Some(oid) => chat::advance(&mut *c, job, oid).await?,
            None => false,
        };
    let rejected_switch = job.previous_selection != job.run.selection
        && chatting
        && safe
        && !out.sent
        && !out.reap_failed
        && !out.interrupted
        && control.is_none()
        && !user_pause
        && matches!(
            out.error,
            Some(
                "policy_unsupported"
                    | "unsupported_configuration"
                    | "auth_required"
                    | "runtime_unavailable"
            )
        );
    let prompt = out.permission.as_deref();
    let (state, error) = if out.reap_failed || out.error == Some("reap_unconfirmed") {
        ("needs_attention", Some("reap_unconfirmed"))
    } else if control.as_deref() == Some("cancel") {
        ("cancelled", Some("user_cancelled"))
    } else if user_pause {
        (
            "paused",
            if stopped_clean.is_some() {
                Some("user_cancelled")
            } else if !safe && !completed_before_stop {
                Some(out.stop_blocker.unwrap_or("dispatch_uncertain"))
            } else {
                None
            },
        )
    } else if out.interrupted {
        (
            "interrupted",
            Some(if safe {
                "host_interrupted"
            } else {
                "dispatch_uncertain"
            }),
        )
    } else if control.as_deref() == Some("pause") {
        if safe && prompt.is_some() && out.parked.is_some() {
            ("waiting_permission", None)
        } else {
            ("paused", (!safe).then_some("dispatch_uncertain"))
        }
    } else if rejected_switch {
        chat::hold(&mut *c, id, "undelivered").await?;
        ("prepared", out.error)
    } else if unanswered {
        ("needs_attention", Some("fresh_approval_required"))
    } else if granted && (out.error.is_some() || out.parked.is_some() || out.result.is_none()) {
        ("needs_attention", Some("permission_action_uncertain"))
    } else if recovery.is_some() {
        ("interrupted", Some("runtime_timeout"))
    } else if let Some(code) = out.error {
        let state = match code {
            "policy_unsupported" if !out.sent => "paused",
            "worktree_changed" | "stale_state" | "dirty_worktree" | "unproven_pause" => {
                "needs_attention"
            }
            _ => "failed",
        };
        (state, Some(code))
    } else if !valid(&mut *c, job, "running").await? {
        ("needs_attention", Some("stale_state"))
    } else if out.parked.is_some() && job.run.follow_up.is_some() {
        ("needs_attention", Some("unproven_pause"))
    } else if out.parked.is_some() {
        (
            if prompt.is_some() {
                "waiting_permission"
            } else {
                "paused"
            },
            None,
        )
    } else if prompt.is_some() {
        ("needs_attention", Some("unproven_pause"))
    } else if let Some(oid) = &out.result {
        if chatting {
            if chat::advance(&mut *c, job, oid).await? {
                ("prepared", None)
            } else {
                ("needs_attention", Some("protocol_error"))
            }
        } else if has_builder_completion(&mut *c, &job.run, true).await? {
            publish(&mut *c, id, oid).await?;
            ("completed", None)
        } else {
            ("failed", Some("protocol_error"))
        }
    } else {
        ("needs_attention", Some("worktree_changed"))
    };
    if sqlx::query(
        "UPDATE worker_runs SET reaped=?,dispatch=CASE WHEN ? THEN dispatch ELSE ? END,error_code=?
         WHERE operation_id=? AND attempt_id=? AND generation=? AND reaped=0",
    )
    .bind(!out.reap_failed)
    .bind(out.reap_failed || (chatting && out.sent))
    .bind(if out.sent {
        "dispatched"
    } else {
        "not_dispatched"
    })
    .bind(error)
    .bind(op)
    .bind(id)
    .bind(to_i64(job.generation)?)
    .execute(&mut *c)
    .await?
    .rows_affected()
        != 1
    {
        return Err(invalid_query());
    }
    if (state == "prepared" || completed_before_stop)
        && !rejected_switch
        && let Some(turn) = &out.native
    {
        native_resume::advance(
            &mut *c,
            job,
            turn,
            out.result.as_deref().ok_or_else(invalid_query)?,
        )
        .await?;
    }
    if let Some((oid, turn)) = recovery {
        sqlx::query("INSERT INTO worker_native_timeout_recoveries VALUES(?,?)")
            .bind(op)
            .bind(oid)
            .execute(&mut *c)
            .await?;
        native_resume::advance(&mut *c, job, turn, oid).await?;
    }
    if let Some(oid) = stopped_clean {
        chat::stop_boundary(&mut *c, job, oid).await?;
    }
    let resumable =
        (safe || recovery.is_some() || stopped_clean.is_some() || completed_before_stop)
            && !out.reap_failed;
    if chatting
        && state != "prepared"
        && !(resumable && matches!(state, "paused" | "interrupted" | "waiting_permission"))
    {
        let claimed = if out.reap_failed
            || out.error == Some("dispatch_uncertain")
            || (out.sent && (out.interrupted || control.is_some()))
        {
            "uncertain"
        } else if !out.sent {
            "undelivered"
        } else {
            "failed"
        };
        if user_pause {
            chat::hold(&mut *c, id, claimed).await?;
        } else {
            chat::retire(&mut *c, id, claimed).await?;
        }
    }
    // A provider dispatch is not an action-use receipt. Legacy rows remain
    // historical only; the new per-action CAS below is the sole claim path.
    let mut checkpoint = out.parked.as_deref();
    let mut waiting = prompt;
    if !out.sent {
        checkpoint = job.run.checkpoint.as_deref();
        waiting = job.run.answer.as_ref().map(|a| a.permission_id.as_str());
    }
    sqlx::query(
        "UPDATE worker_control SET intent=NULL,checkpoint=?,permission_id=?,safe=?
               WHERE attempt_id=?",
    )
    .bind(checkpoint)
    .bind(waiting)
    .bind(state == "prepared" || resumable)
    .bind(id)
    .execute(&mut *c)
    .await?;
    // Never alter a newer version. Preserve dispatch and reap evidence even if it moved.
    let attempt_updated = sqlx::query(
        "UPDATE lifecycle_worker_attempts SET state=?,error_code=?,version=version+1
               WHERE attempt_id=? AND version=? AND state IN ('starting','running','pausing')",
    )
    .bind(state)
    .bind(if rejected_switch { None } else { error })
    .bind(id)
    .bind(to_i64(job.generation)?)
    .execute(&mut *c)
    .await?
    .rows_affected()
        == 1;
    if attempt_updated
        && (!user_pause || error == Some("reap_unconfirmed"))
        && matches!(state, "failed" | "needs_attention")
        && !matches!(
            error,
            Some("dirty_worktree" | "reply_too_large" | "protocol_error")
        )
    {
        sqlx::query(
            "INSERT INTO worker_leader_notices(event_id,attempt_id,kind) VALUES(?,?,'worker_blocked')
             ON CONFLICT(attempt_id,kind) DO NOTHING",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(id)
        .execute(c)
        .await?;
    }
    Ok((state, error, attempt_updated))
}

pub(super) async fn action_schema(c: &mut SqliteConnection) -> sqlx::Result<bool> {
    #[cfg(not(test))]
    {
        let _ = c;
        Ok(true)
    }
    // Historical fixtures exercise the reservation path before action requests existed.
    #[cfg(test)]
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema
         WHERE type='table' AND name='worker_action_requests')",
    )
    .fetch_one(c)
    .await
}

fn unchanged(path: &Path, directory: &str) -> bool {
    git::exact(path).is_ok() && git::stamp(path).is_ok_and(|s| s == directory)
}

async fn current_proof(
    c: &mut SqliteConnection,
    job: &Job,
    proof: &PermissionProof,
) -> sqlx::Result<bool> {
    let run = &job.run;
    Ok(run.selection.configuration.agent_id == "pi"
        && run.permission_mode != PermissionMode::FullAccess
        && run.answer.is_none()
        && run.checkpoint.is_none()
        && proof.attempt_id == run.attempt.attempt_id
        && slices::uuid(&proof.permission_id).as_ref() == Some(&proof.permission_id)
        && proof.action_sha256.len() == 64
        && proof
            .action_sha256
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        && restricted::context(run, &job.directory).as_ref() == Some(&proof.context_sha256)
        && unchanged(&run.cwd, &job.directory)
        && mode(&mut *c, &run.build.build_id).await? == mode_name(run.permission_mode)
        && valid(c, job, "running").await?)
}

// BEGIN IMMEDIATE belongs to the caller. Only one exact request can be open.
// This cannot publish a decision or grant based on assistant output or a label.
pub(super) async fn request_action(
    c: &mut SqliteConnection,
    job: &Job,
    proof: &PermissionProof,
    summary: &str,
    automatic: bool,
) -> sqlx::Result<bool> {
    if summary.trim().is_empty()
        || summary.len() > 1024
        || summary.chars().any(char::is_control)
        || !current_proof(&mut *c, job, proof).await?
    {
        return Ok(false);
    }
    let run = &job.run;
    Ok(sqlx::query(
        "INSERT INTO worker_action_requests(
           permission_id,attempt_id,operation_id,action_sha256,context_sha256,summary,mode,
           selection_json,path,directory_id,checkpoint,base_commit,branch,round,phase_version,
           automatic,decision)
         SELECT ?1,k.attempt_id,r.operation_id,?2,?3,?4,?5,k.selection_json,?6,?7,k.checkpoint,
                ?8,?9,?10,?11,?12,CASE WHEN ?12 THEN 'allow' END
         FROM worker_control k JOIN worker_runs r USING(attempt_id)
         WHERE k.attempt_id=?13 AND r.operation_id=?14 AND r.reaped=0
           AND r.process_group IS NOT NULL AND r.dispatch='dispatched'
           AND k.permission_id IS NULL AND k.checkpoint IS NULL
           AND NOT EXISTS(SELECT 1 FROM worker_permissions WHERE permission_id=?1)
           AND (SELECT count(*) FROM worker_action_requests WHERE operation_id=?14)<128",
    )
    .bind(&proof.permission_id)
    .bind(&proof.action_sha256)
    .bind(&proof.context_sha256)
    .bind(summary)
    .bind(mode_name(run.permission_mode))
    .bind(run.cwd.to_str())
    .bind(&job.directory)
    .bind(&job.pin)
    .bind(&job.branch)
    .bind(i64::from(job.phase.0))
    .bind(to_i64(job.phase.1)?)
    .bind(automatic)
    .bind(&proof.attempt_id)
    .bind(&run.operation_id)
    .execute(c)
    .await?
    .rows_affected()
        == 1)
}

pub(super) async fn pending_action(
    c: &mut SqliteConnection,
    id: &str,
) -> sqlx::Result<Option<(String, String)>> {
    if !action_schema(&mut *c).await? {
        return Ok(None);
    }
    sqlx::query_as(
        "SELECT permission_id,summary FROM worker_live_actions
         WHERE attempt_id=? AND decision IS NULL AND automatic=0",
    )
    .bind(id)
    .fetch_optional(c)
    .await
}

// HTTP answers are durable decisions only. Never reserve a slot, redispatch,
// or use a decision to authorize a pending call in another provider process.
pub(super) async fn decide(
    c: &mut SqliteConnection,
    id: &str,
    permission: &str,
    decision: &str,
) -> sqlx::Result<std::result::Result<bool, &'static str>> {
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM worker_action_requests WHERE attempt_id=?1 AND permission_id=?2)
          OR EXISTS(SELECT 1 FROM worker_permissions WHERE attempt_id=?1 AND permission_id=?2)",
    )
    .bind(id)
    .bind(permission)
    .fetch_one(&mut *c)
    .await?;
    if !exists {
        return Ok(Err("permission_not_found"));
    }
    let Some((path, directory, prior)) = sqlx::query_as::<_, (String, String, Option<String>)>(
        "SELECT path,directory_id,decision FROM worker_live_actions
             WHERE attempt_id=? AND permission_id=? AND automatic=0",
    )
    .bind(id)
    .bind(permission)
    .fetch_optional(&mut *c)
    .await?
    else {
        return Ok(Err("stale_state"));
    };
    if !unchanged(Path::new(&path), &directory) {
        return Ok(Err("stale_state"));
    }
    if let Some(previous) = prior {
        return Ok(if previous == decision {
            Ok(false)
        } else {
            Err("stale_state")
        });
    }
    let updated = sqlx::query(
        "UPDATE worker_action_requests SET decision=?
         WHERE permission_id=? AND attempt_id=? AND disposition='open' AND decision IS NULL",
    )
    .bind(decision)
    .bind(permission)
    .bind(id)
    .execute(c)
    .await?
    .rows_affected();
    Ok(if updated == 1 {
        Ok(true)
    } else {
        Err("stale_state")
    })
}

// Missing or mismatched proof is not an outstanding decision. Distinguish it
// from a still-live, unanswered request so the bridge cannot wait on stale data.
pub(super) async fn decision(
    c: &mut SqliteConnection,
    op: &str,
    proof: &PermissionProof,
) -> sqlx::Result<Option<bool>> {
    sqlx::query_scalar(
        "SELECT decision='allow' FROM worker_live_actions
         WHERE permission_id=? AND attempt_id=? AND operation_id=?
           AND action_sha256=? AND context_sha256=?",
    )
    .bind(&proof.permission_id)
    .bind(&proof.attempt_id)
    .bind(op)
    .bind(&proof.action_sha256)
    .bind(&proof.context_sha256)
    .fetch_one(c)
    .await
}

pub(super) async fn authorize(
    c: &mut SqliteConnection,
    job: &Job,
    proof: &PermissionProof,
    allow: bool,
) -> sqlx::Result<bool> {
    let op = &job.run.operation_id;
    if !current_proof(&mut *c, job, proof).await?
        || decision(&mut *c, op, proof).await? != Some(allow)
    {
        return Ok(false);
    }
    if sqlx::query(
        "UPDATE worker_action_requests SET disposition='claimed'
         WHERE permission_id=? AND attempt_id=? AND operation_id=? AND action_sha256=?
           AND context_sha256=? AND decision=? AND disposition='open'",
    )
    .bind(&proof.permission_id)
    .bind(&proof.attempt_id)
    .bind(op)
    .bind(&proof.action_sha256)
    .bind(&proof.context_sha256)
    .bind(if allow { "allow" } else { "deny" })
    .execute(&mut *c)
    .await?
    .rows_affected()
        != 1
    {
        return Ok(false);
    }
    if sqlx::query(
        "INSERT INTO worker_action_receipts
         SELECT permission_id,attempt_id,operation_id,action_sha256,context_sha256,decision
         FROM worker_action_requests WHERE permission_id=? AND disposition='claimed'",
    )
    .bind(&proof.permission_id)
    .execute(c)
    .await?
    .rows_affected()
        != 1
    {
        return Err(invalid_query());
    }
    Ok(true)
}
