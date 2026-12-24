//! Recompute the recommendation and compare the complete Build ledger under an
//! immediate transaction. A Git observation alone never entitles us to a slot.
use super::{
    Scheduler, idle, stopping,
    store::{self, Attempt, Ledger, Lookup, Member},
    trees,
};
use crate::builds::git;
use reylo::sqlx::{self, Connection as _, SqliteConnection};
use sakti_scheduler::{Mission, SliceState, schedule};
use std::{collections::BTreeSet, path::Path};
use uuid::Uuid;

const CAPACITY: usize = 2;
type Skipped = BTreeSet<(String, String)>;

const ORDERED_QUERY: &str = "SELECT a.mission_id FROM mission_approvals a
         JOIN build_authorizations b USING(mission_id)
         JOIN slice_generations g USING(build_id)
         WHERE g.state='ready' ORDER BY a.sequence";
const GENERATION_QUERY: &str = "SELECT round,version FROM lifecycle_state WHERE build_id=?";
const OBSERVED_QUERY: &str = "SELECT w.state,k.intent,i.attempt_id IS NOT NULL,
              EXISTS(SELECT 1 FROM worker_runs r WHERE r.attempt_id=w.attempt_id AND r.reaped=0)
             FROM lifecycle_current_workers x
             JOIN lifecycle_worker_attempts w USING(attempt_id,build_id,slice_id,project_id)
             LEFT JOIN worker_control k USING(attempt_id)
             LEFT JOIN lifecycle_integrations i USING(attempt_id,build_id,slice_id,project_id)
             WHERE x.build_id=? AND x.slice_id=? AND x.project_id=? AND x.attempt_id=?";
const PENDING_APPROVALS_INSTALLED: &str =
    "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='codemode_pending_approvals')";
const PENDING_APPROVAL_ACTIVE: &str =
    "SELECT EXISTS(SELECT 1 FROM codemode_pending_approvals p JOIN worker_runs r
                    ON r.operation_id=p.turn_id AND r.attempt_id=p.conversation_id
                    WHERE p.scope='worker' AND p.status='pending' AND r.reaped=0 AND r.attempt_id=?1)";
const WORKER_CHAT_INSTALLED: &str = "SELECT EXISTS(SELECT 1 FROM sqlite_schema
                       WHERE type='table' AND name='worker_chat_attempts')";
const IDLE_WORKER_CHAT_QUERY: &str = "SELECT EXISTS(
             SELECT 1 FROM worker_chat_attempts a JOIN worker_control k USING(attempt_id)
             WHERE a.attempt_id=? AND a.state='open' AND a.clean_oid IS NOT NULL
               AND k.safe=1 AND k.intent IS NULL
               AND k.checkpoint IS NULL AND k.permission_id IS NULL
               AND NOT EXISTS (SELECT 1 FROM worker_chat_messages m
                               WHERE m.attempt_id=a.attempt_id AND m.status!='replied')
         )";
const CURSOR_QUERY: &str = "SELECT last_mission FROM slice_cursor WHERE singleton=1";

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Candidate {
    pub ledger: Ledger,
    pub slice: String,
    pub project: String,
    pub prior: Option<String>,
    pub resume: bool,
    generation: Option<(u32, u64)>,
}

impl Candidate {
    pub fn member(&self) -> Option<&Member> {
        self.ledger.members.iter().find(|m| m.id == self.project)
    }
}

#[derive(Clone)]
pub(crate) struct Job {
    pub target: Candidate,
    pub attempt: Attempt,
    pub prepared: bool,
}

#[allow(clippy::too_many_arguments)]
fn map_slice_state(
    s: &store::Published,
    ready: bool,
    status: &str,
    intent: Option<&str>,
    integrated: bool,
    active: bool,
    paused: bool,
    idle_chat: bool,
) -> SliceState {
    use SliceState::*;
    let pending = if ready { Pending } else { Paused };
    match (status, intent) {
        _ if paused => WaitingForApproval,
        _ if active => Running,
        _ if s.retired => Cancelled,
        _ if idle_chat => Paused,
        ("completed", _) if integrated => Integrated,
        ("completed", _) => AwaitingIntegration,
        ("prepared" | "starting" | "running" | "pausing", _) => Starting,
        ("failed" | "cancelled" | "needs_attention", Some("retry")) if !integrated => pending,
        ("paused" | "interrupted" | "waiting_permission", Some("resume")) if ready => ResumeReady,
        ("paused", _) => Paused,
        ("interrupted", _) => Interrupted,
        ("waiting_permission", _) => WaitingForApproval,
        ("cancelled", _) => Cancelled,
        _ => Failed,
    }
}

fn fallback_slice_state(s: &store::Published) -> Option<SliceState> {
    use SliceState::*;
    if s.retired {
        return Some(Cancelled);
    }
    match s.state.as_str() {
        "preparing" | "prepared" => Some(Starting),
        "needs_attention" => Some(Failed),
        _ => None,
    }
}

async fn ordered_sqlx(db: &mut SqliteConnection) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar(ORDERED_QUERY).fetch_all(&mut *db).await
}

async fn generation_sqlx(
    db: &mut SqliteConnection,
    build: &str,
) -> sqlx::Result<Option<(u32, u64)>> {
    if !store::installed_sqlx(db).await? {
        return Ok(None);
    }
    let row: Option<(u32, i64)> = sqlx::query_as(GENERATION_QUERY)
        .bind(build)
        .fetch_optional(&mut *db)
        .await?;
    match row {
        Some((round, version)) => Ok(Some((
            round,
            u64::try_from(version).map_err(|_| store::invalid_query())?,
        ))),
        None => Ok(None),
    }
}

async fn idle_worker_chat_sqlx(db: &mut SqliteConnection, attempt_id: &str) -> sqlx::Result<bool> {
    if !sqlx::query_scalar::<_, bool>(WORKER_CHAT_INSTALLED)
        .fetch_one(&mut *db)
        .await?
    {
        return Ok(false);
    }
    sqlx::query_scalar::<_, bool>(IDLE_WORKER_CHAT_QUERY)
        .bind(attempt_id)
        .fetch_one(&mut *db)
        .await
}

async fn state_sqlx(
    db: &mut SqliteConnection,
    build: &str,
    s: &store::Published,
    ready: bool,
) -> sqlx::Result<SliceState> {
    use SliceState::*;
    let pending = if ready { Pending } else { Paused };
    let Some(a) = &s.attempt else {
        return Ok(if s.retired { Cancelled } else { pending });
    };
    if store::installed_sqlx(db).await? {
        let observed: Option<(String, Option<String>, bool, bool)> = sqlx::query_as(OBSERVED_QUERY)
            .bind(build)
            .bind(&s.declaration.id)
            .bind(&s.declaration.project_id)
            .bind(&a.attempt_id)
            .fetch_optional(&mut *db)
            .await?;
        if let Some((status, intent, integrated, active)) = observed {
            // A durable pause is not a spare process/reap receipt. It only lets
            // the planner prepare another slice; the execution pump owns permits.
            let paused = active
                && status == "running"
                && intent.is_none()
                && sqlx::query_scalar::<_, bool>(PENDING_APPROVALS_INSTALLED)
                    .fetch_one(&mut *db)
                    .await?
                && sqlx::query_scalar::<_, bool>(PENDING_APPROVAL_ACTIVE)
                    .bind(&a.attempt_id)
                    .fetch_one(&mut *db)
                    .await?;
            let idle_chat = status == "prepared"
                && intent.is_none()
                && !integrated
                && !active
                && idle_worker_chat_sqlx(db, &a.attempt_id).await?;
            return Ok(map_slice_state(
                s,
                ready,
                &status,
                intent.as_deref(),
                integrated,
                active,
                paused,
                idle_chat,
            ));
        }
    }
    fallback_slice_state(s).ok_or_else(store::invalid_query)
}

pub(crate) async fn candidate_sqlx(
    db: &mut SqliteConnection,
    skip: &Skipped,
) -> sqlx::Result<Option<Candidate>> {
    let cursor: Option<String> = sqlx::query_scalar(CURSOR_QUERY).fetch_one(&mut *db).await?;
    let mut missions = Vec::new();
    for id in ordered_sqlx(db).await? {
        let Lookup::Found(snapshot) = store::lookup_sqlx(db, &id).await? else {
            return Err(store::invalid_query());
        };
        let ready = store::ledger_sqlx(db, &snapshot.build_id).await?.is_some()
            && store::enabled_sqlx(db, &snapshot.build_id).await?;
        let mut slices = Vec::new();
        let held = super::adjustment::held_sqlx(db, &snapshot.build_id).await?;
        for s in snapshot.slices {
            let eligible = ready
                && !held.contains(&s.declaration.id)
                && !skip.contains(&(snapshot.build_id.clone(), s.declaration.project_id.clone()));
            let state = state_sqlx(db, &snapshot.build_id, &s, eligible).await?;
            slices.push(s.declaration.scheduled(state));
        }
        missions.push(Mission { id, slices });
    }
    let recommendations =
        schedule(&missions, CAPACITY, cursor.as_deref()).map_err(|_| store::invalid_query())?;
    // Consume just the first grant. Recompute after every actual reservation.
    let Some(grant) = recommendations.grants.into_iter().next() else {
        return Ok(None);
    };
    let Lookup::Found(snapshot) = store::lookup_sqlx(db, &grant.mission_id).await? else {
        return Err(store::invalid_query());
    };
    let slice = snapshot
        .slices
        .into_iter()
        .find(|s| s.declaration.id == grant.slice_id)
        .ok_or_else(store::invalid_query)?;
    let ledger = store::ledger_sqlx(db, &snapshot.build_id)
        .await?
        .ok_or_else(store::invalid_query)?;
    let target = Candidate {
        ledger,
        slice: grant.slice_id,
        project: slice.declaration.project_id,
        prior: slice.attempt.map(|a| a.attempt_id),
        resume: grant.action == sakti_scheduler::Action::ResumeExisting,
        generation: generation_sqlx(db, &snapshot.build_id).await?,
    };
    target.member().ok_or_else(store::invalid_query)?;
    Ok(Some(target))
}

#[cfg(test)]
pub(crate) async fn claim_sqlx(
    db: &mut SqliteConnection,
    root: &Path,
    target: &Candidate,
    skip: &Skipped,
    pin: &str,
) -> sqlx::Result<Option<Job>> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let job = claim_in_tx_sqlx(&mut tx, root, target, skip, pin).await?;
    if job.is_some() || target.resume {
        tx.commit().await?;
    } else {
        tx.rollback().await?;
    }
    Ok(job)
}

async fn claim_in_tx_sqlx(
    tx: &mut SqliteConnection,
    root: &Path,
    target: &Candidate,
    skip: &Skipped,
    pin: &str,
) -> sqlx::Result<Option<Job>> {
    if candidate_sqlx(tx, skip).await?.as_ref() != Some(target) {
        return Ok(None);
    }
    if target.resume {
        promote_sqlx(tx, target).await?;
        return Ok(None);
    }
    if let Some(id) = &target.prior
        && target.slice == "builder"
        && let Some(member) = target.member()
    {
        let prior: Option<(String, String)> =
            sqlx::query_as("SELECT branch,path FROM slice_attempts WHERE attempt_id=?")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?;
        if prior
            .as_ref()
            .is_some_and(|(branch, path)| *branch == member.branch && *path == member.path)
        {
            if sqlx::query(
                "UPDATE worker_control SET intent=NULL,safe=1,checkpoint=NULL,permission_id=NULL
                 WHERE attempt_id=? AND intent='retry'
                 AND NOT EXISTS(SELECT 1 FROM worker_runs WHERE attempt_id=?1 AND reaped=0)",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?
            .rows_affected()
                != 1
            {
                return Err(store::invalid_query());
            }
            if sqlx::query(
                "UPDATE lifecycle_worker_attempts SET state='prepared',error_code=NULL,version=version+1
                 WHERE attempt_id=? AND state IN ('failed','cancelled','needs_attention')
                 AND NOT EXISTS(SELECT 1 FROM lifecycle_completed_attempts WHERE attempt_id=?1)",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?
            .rows_affected() != 1 {
                return Err(store::invalid_query());
            }
            sqlx::query(
                "UPDATE slice_attempts SET state='preparing',error_code=NULL
                 WHERE attempt_id=? AND state='needs_attention'",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?;
            return Ok(None);
        }
    }
    if let Some(id) = &target.prior {
        // Only replace the v8 active reservation; historical lifecycle rows and Git are immutable.
        if sqlx::query(
            "UPDATE worker_control SET intent=NULL WHERE attempt_id=? AND intent='retry'",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            != 1
            || sqlx::query(
                "DELETE FROM lifecycle_current_workers WHERE attempt_id=? AND NOT EXISTS
               (SELECT 1 FROM lifecycle_integrations WHERE build_id=? AND slice_id=?)",
            )
            .bind(id)
            .bind(&target.ledger.build)
            .bind(&target.slice)
            .execute(&mut *tx)
            .await?
            .rows_affected()
                != 1
            || sqlx::query("DELETE FROM slice_attempts WHERE attempt_id=?")
                .bind(id)
                .execute(&mut *tx)
                .await?
                .rows_affected()
                != 1
        {
            return Err(store::invalid_query());
        }
    }
    if !git::oid(pin) {
        return Err(store::invalid_query());
    }
    let mission = &target.ledger.mission;
    let attempt_id = Uuid::new_v4().to_string();
    let direct = if target.slice == "builder" {
        sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM orchestration_approvals a
            JOIN build_authorizations b USING(mission_id,revision)
            JOIN orchestration_handoffs h USING(build_id)
            WHERE b.build_id=? AND a.mode='seq' AND h.step_id='builder')",
        )
        .bind(&target.ledger.build)
        .fetch_one(&mut *tx)
        .await?
    } else {
        false
    };
    let (path, branch, directory_id) = if direct {
        let member = target.member().ok_or_else(store::invalid_query)?;
        let path = trees::mission_path(root, mission, &member.id);
        if path != std::path::Path::new(&member.path) {
            return Err(store::invalid_query());
        }
        (
            path,
            member.branch.clone(),
            Some(member.directory_id.clone()),
        )
    } else {
        (
            trees::path(root, mission, &attempt_id),
            format!("sakti/w/{mission}/{attempt_id}"),
            None,
        )
    };
    let attempt = Attempt {
        branch,
        path: path.to_str().ok_or_else(store::invalid_query)?.to_owned(),
        attempt_id,
        base_commit: pin.to_owned(),
        error_code: None,
        directory_id,
    };
    sqlx::query(
        "INSERT INTO slice_attempts(build_id,slice_id,project_id,attempt_id,base_commit,branch,path,directory_id,state)
         VALUES(?,?,?,?,?,?,?,?,'preparing')",
    )
    .bind(&target.ledger.build)
    .bind(&target.slice)
    .bind(&target.project)
    .bind(&attempt.attempt_id)
    .bind(&attempt.base_commit)
    .bind(&attempt.branch)
    .bind(&attempt.path)
    .bind(&attempt.directory_id)
    .execute(&mut *tx)
    .await?;
    if sqlx::query("UPDATE slice_cursor SET last_mission=? WHERE singleton=1")
        .bind(mission)
        .execute(&mut *tx)
        .await?
        .rows_affected()
        != 1
    {
        return Err(store::invalid_query());
    }
    Ok(Some(Job {
        target: target.clone(),
        attempt,
        prepared: false,
    }))
}

// Resume is an ordinary scheduler grant. No Git or pin observation is needed.
async fn promote_sqlx(db: &mut SqliteConnection, target: &Candidate) -> sqlx::Result<()> {
    let id = target.prior.as_ref().ok_or_else(store::invalid_query)?;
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
        return Err(store::invalid_query());
    }
    Ok(())
}

// A startup audit checks already prepared attempts too. Missing or changed
// prepared artifacts are never recreated; a preparing attempt may resume.
async fn outstanding_sqlx(tx: &mut SqliteConnection, audit: bool) -> sqlx::Result<Vec<Job>> {
    sqlx::query(
        "UPDATE slice_attempts SET state='needs_attention',error_code='project_unavailable'
         WHERE state!='needs_attention' AND build_id IN
            (SELECT build_id FROM build_authorizations WHERE state IN ('failed','interrupted'))",
    )
    .execute(&mut *tx)
    .await?;
    let mut jobs = Vec::new();
    for id in ordered_sqlx(tx).await? {
        let Lookup::Found(snapshot) = store::lookup_sqlx(tx, &id).await? else {
            return Err(store::invalid_query());
        };
        let Some(ledger) = store::ledger_sqlx(tx, &snapshot.build_id).await? else {
            continue;
        };
        for s in snapshot.slices {
            if s.retired {
                continue;
            }
            // Once imported the Worker owns the tree. A real Worker HEAD can move off its pin.
            if !(s.state == "preparing"
                && s.declaration.id == "builder"
                && s.attempt.as_ref().is_some_and(|a| {
                    a.branch == format!("sakti/m/{id}/{}", s.declaration.project_id)
                }))
                && store::installed_sqlx(tx).await?
                && let Some(attempt) = &s.attempt
                && sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS(SELECT 1 FROM lifecycle_worker_attempts WHERE attempt_id=?)",
                )
                .bind(&attempt.attempt_id)
                .fetch_one(&mut *tx)
                .await?
            {
                continue;
            }
            let prepared = s.state == "prepared";
            if s.state != "preparing" && !(prepared && audit) {
                continue;
            }
            jobs.push(Job {
                target: Candidate {
                    ledger: ledger.clone(),
                    slice: s.declaration.id,
                    project: s.declaration.project_id,
                    prior: None,
                    resume: false,
                    generation: generation_sqlx(tx, &ledger.build).await?,
                },
                attempt: s.attempt.ok_or_else(store::invalid_query)?,
                prepared,
            });
        }
    }
    Ok(jobs)
}

impl Scheduler {
    async fn pass(&self, audit: bool, stop: &git::Stop) -> sqlx::Result<()> {
        let stopped = self
            .store
            .write(crate::db::Policy::Worker, async |tx| {
                if stopping(stop) {
                    return Ok(true);
                }
                super::adjustment::advance(tx).await?;
                Ok(false)
            })
            .await?;
        if stopped {
            return Ok(());
        }
        let jobs = self
            .store
            .write(crate::db::Policy::Worker, async |tx| {
                outstanding_sqlx(tx, audit).await
            })
            .await?;
        for job in jobs {
            if stopping(stop) {
                return Ok(());
            }
            self.prepare(job, stop).await?;
        }
        // A Project unavailable before pinning cannot produce a truthful
        // attempt. Skip it this pass only; don't consume capacity or the cursor.
        let mut skipped = Skipped::new();
        while !stopping(stop) {
            let next = {
                let mut db = self.store.connect(crate::db::Policy::Worker).await?;
                let mut tx = db.begin().await?;
                let next = candidate_sqlx(&mut tx, &skipped).await?;
                tx.commit().await?;
                next
            };
            let Some(target) = next else { break };
            let pin = if target.resume {
                Ok(String::new())
            } else {
                self.pin(&target, stop).await
            };
            let Ok(pin) = pin else {
                skipped.insert((target.ledger.build, target.project));
                continue;
            };
            if stopping(stop) {
                break;
            }
            let root = self.store.0.clone();
            let skip = skipped.clone();
            let job = self
                .store
                .write(crate::db::Policy::Worker, async |tx| {
                    if stopping(stop) {
                        return Ok(None);
                    }
                    claim_in_tx_sqlx(tx, &root, &target, &skip, &pin).await
                })
                .await?;
            if let Some(job) = job {
                self.prepare(job, stop).await?;
            }
        }
        Ok(())
    }

    pub(crate) async fn pump(&self, stop: &git::Stop) {
        let mut audit = true;
        while !stopping(stop) {
            match self.pass(audit, stop).await {
                Ok(()) => audit = false,
                Err(_) => tracing::warn!(event = "work_slice_claim_store_unavailable"),
            }
            idle(stop).await;
        }
    }
}
