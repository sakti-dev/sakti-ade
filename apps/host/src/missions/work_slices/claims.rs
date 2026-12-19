//! Recompute the recommendation and compare the complete Build ledger under an
//! immediate transaction. A Git observation alone never entitles us to a slot.
use super::{
    Scheduler, idle, stopping,
    store::{self, Attempt, Ledger, Lookup, Member},
    trees,
};
use crate::builds::git;
use rusqlite::{Connection, Error, OptionalExtension, Result, TransactionBehavior, params};
use sakti_scheduler::{Mission, SliceState, schedule};
use std::{collections::BTreeSet, path::Path};
use uuid::Uuid;

const CAPACITY: usize = 2;
type Skipped = BTreeSet<(String, String)>;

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

fn ordered(c: &Connection) -> Result<Vec<String>> {
    c.prepare(
        "SELECT a.mission_id FROM mission_approvals a
         JOIN build_authorizations b USING(mission_id)
         JOIN slice_generations g USING(build_id)
         WHERE g.state='ready' ORDER BY a.sequence",
    )?
    .query_map([], |r| r.get(0))?
    .collect()
}

fn generation(c: &Connection, build: &str) -> Result<Option<(u32, u64)>> {
    if !store::installed(c)? {
        return Ok(None);
    }
    c.query_row(
        "SELECT round,version FROM lifecycle_state WHERE build_id=?",
        [build],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

fn state(c: &Connection, build: &str, s: &store::Published, ready: bool) -> Result<SliceState> {
    use SliceState::*;
    let pending = if ready { Pending } else { Paused };
    let Some(a) = &s.attempt else {
        return Ok(if s.retired { Cancelled } else { pending });
    };
    if store::installed(c)? {
        let observed = c
            .query_row(
                "SELECT w.state,k.intent,i.attempt_id IS NOT NULL,
              EXISTS(SELECT 1 FROM worker_runs r WHERE r.attempt_id=w.attempt_id AND r.reaped=0)
             FROM lifecycle_current_workers x
             JOIN lifecycle_worker_attempts w USING(attempt_id,build_id,slice_id,project_id)
             LEFT JOIN worker_control k USING(attempt_id)
             LEFT JOIN lifecycle_integrations i USING(attempt_id,build_id,slice_id,project_id)
             WHERE x.build_id=? AND x.slice_id=? AND x.project_id=? AND x.attempt_id=?",
                params![
                    build,
                    s.declaration.id,
                    s.declaration.project_id,
                    a.attempt_id
                ],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, bool>(2)?,
                        r.get::<_, bool>(3)?,
                    ))
                },
            )
            .optional()?;
        if let Some((status, intent, integrated, active)) = observed {
            // A durable pause is not a spare process/reap receipt. It only lets
            // the planner prepare another slice; the execution pump owns permits.
            let paused=active && status=="running" && intent.is_none()
                && c.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='codemode_pending_approvals')",[],|r|r.get::<_,bool>(0))?
                && c.query_row("SELECT EXISTS(SELECT 1 FROM codemode_pending_approvals p JOIN worker_runs r
                    ON r.operation_id=p.turn_id AND r.attempt_id=p.conversation_id
                    WHERE p.scope='worker' AND p.status='pending' AND r.reaped=0 AND r.attempt_id=?1)",
                    [&a.attempt_id],|r|r.get::<_,bool>(0))?;
            let idle_chat = status == "prepared"
                && intent.is_none()
                && !integrated
                && !active
                && idle_worker_chat(c, &a.attempt_id)?;
            return Ok(match (status.as_str(), intent.as_deref()) {
                _ if paused => WaitingForApproval,
                _ if active => Running,
                _ if s.retired => Cancelled,
                _ if idle_chat => Paused,
                ("completed", _) if integrated => Integrated,
                ("completed", _) => AwaitingIntegration,
                ("prepared" | "starting" | "running" | "pausing", _) => Starting,
                ("failed" | "cancelled" | "needs_attention", Some("retry")) if !integrated => {
                    pending
                }
                ("paused" | "interrupted" | "waiting_permission", Some("resume")) if ready => {
                    ResumeReady
                }
                ("paused", _) => Paused,
                ("interrupted", _) => Interrupted,
                ("waiting_permission", _) => WaitingForApproval,
                ("cancelled", _) => Cancelled,
                _ => Failed,
            });
        }
    }
    if s.retired {
        return Ok(Cancelled);
    }
    Ok(match s.state.as_str() {
        "preparing" | "prepared" => Starting,
        "needs_attention" => Failed,
        _ => return Err(Error::InvalidQuery),
    })
}

fn idle_worker_chat(c: &Connection, attempt_id: &str) -> Result<bool> {
    let installed: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema
                       WHERE type='table' AND name='worker_chat_attempts')",
        [],
        |r| r.get(0),
    )?;
    if !installed {
        return Ok(false);
    }
    c.query_row(
        "SELECT EXISTS(
             SELECT 1 FROM worker_chat_attempts a JOIN worker_control k USING(attempt_id)
             WHERE a.attempt_id=? AND a.state='open' AND a.clean_oid IS NOT NULL
               AND k.safe=1 AND k.intent IS NULL
               AND k.checkpoint IS NULL AND k.permission_id IS NULL
               AND NOT EXISTS (SELECT 1 FROM worker_chat_messages m
                               WHERE m.attempt_id=a.attempt_id AND m.status!='replied')
         )",
        [attempt_id],
        |r| r.get(0),
    )
}

pub(crate) fn candidate(c: &Connection, skip: &Skipped) -> Result<Option<Candidate>> {
    let cursor: Option<String> = c.query_row(
        "SELECT last_mission FROM slice_cursor WHERE singleton=1",
        [],
        |r| r.get(0),
    )?;
    let mut missions = Vec::new();
    for id in ordered(c)? {
        let Lookup::Found(snapshot) = store::lookup(c, &id)? else {
            return Err(Error::InvalidQuery);
        };
        let ready = store::ledger(c, &snapshot.build_id)?.is_some()
            && store::enabled(c, &snapshot.build_id)?;
        let mut slices = Vec::new();
        let held = super::adjustment::held(c, &snapshot.build_id)?;
        for s in snapshot.slices {
            let eligible = ready
                && !held.contains(&s.declaration.id)
                && !skip.contains(&(snapshot.build_id.clone(), s.declaration.project_id.clone()));
            let state = state(c, &snapshot.build_id, &s, eligible)?;
            slices.push(s.declaration.scheduled(state));
        }
        missions.push(Mission { id, slices });
    }
    let recommendations =
        schedule(&missions, CAPACITY, cursor.as_deref()).map_err(|_| Error::InvalidQuery)?;
    // Consume just the first grant. Recompute after every actual reservation.
    let Some(grant) = recommendations.grants.into_iter().next() else {
        return Ok(None);
    };
    let Lookup::Found(snapshot) = store::lookup(c, &grant.mission_id)? else {
        return Err(Error::InvalidQuery);
    };
    let slice = snapshot
        .slices
        .into_iter()
        .find(|s| s.declaration.id == grant.slice_id)
        .ok_or(Error::InvalidQuery)?;
    let ledger = store::ledger(c, &snapshot.build_id)?.ok_or(Error::InvalidQuery)?;
    let target = Candidate {
        ledger,
        slice: grant.slice_id,
        project: slice.declaration.project_id,
        prior: slice.attempt.map(|a| a.attempt_id),
        resume: grant.action == sakti_scheduler::Action::ResumeExisting,
        generation: generation(c, &snapshot.build_id)?,
    };
    target.member().ok_or(Error::InvalidQuery)?;
    Ok(Some(target))
}

pub(crate) fn claim(
    db: &mut Connection,
    root: &Path,
    target: &Candidate,
    skip: &Skipped,
    pin: &str,
) -> Result<Option<Job>> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if candidate(&tx, skip)?.as_ref() != Some(target) {
        return Ok(None);
    }
    if target.resume {
        promote(&tx, target)?;
        tx.commit()?;
        return Ok(None);
    }
    if let Some(id) = &target.prior {
        // Only replace the v8 active reservation; historical lifecycle rows and Git are immutable.
        if tx.execute(
            "UPDATE worker_control SET intent=NULL WHERE attempt_id=? AND intent='retry'",
            [id],
        )? != 1
            || tx.execute(
                "DELETE FROM lifecycle_current_workers WHERE attempt_id=? AND NOT EXISTS
               (SELECT 1 FROM lifecycle_integrations WHERE build_id=? AND slice_id=?)",
                params![id, target.ledger.build, target.slice],
            )? != 1
            || tx.execute("DELETE FROM slice_attempts WHERE attempt_id=?", [id])? != 1
        {
            return Err(Error::InvalidQuery);
        }
    }
    if !git::oid(pin) {
        return Err(Error::InvalidQuery);
    }
    let mission = &target.ledger.mission;
    let attempt_id = Uuid::new_v4().to_string();
    let path = trees::path(root, mission, &attempt_id);
    let attempt = Attempt {
        branch: format!("sakti/w/{mission}/{attempt_id}"),
        path: path.to_str().ok_or(Error::InvalidQuery)?.to_owned(),
        attempt_id,
        base_commit: pin.to_owned(),
        error_code: None,
        directory_id: None,
    };
    tx.execute(
        "INSERT INTO slice_attempts(build_id,slice_id,project_id,attempt_id,base_commit,branch,path,state)
         VALUES(?,?,?,?,?,?,?,'preparing')",
        params![target.ledger.build, target.slice, target.project, attempt.attempt_id,
                attempt.base_commit, attempt.branch, attempt.path],
    )?;
    if tx.execute(
        "UPDATE slice_cursor SET last_mission=? WHERE singleton=1",
        [mission],
    )? != 1
    {
        return Err(Error::InvalidQuery);
    }
    tx.commit()?;
    Ok(Some(Job {
        target: target.clone(),
        attempt,
        prepared: false,
    }))
}

// Resume is an ordinary scheduler grant. No Git or pin observation is needed.
pub(crate) fn promote(c: &Connection, target: &Candidate) -> Result<()> {
    let id = target.prior.as_ref().ok_or(Error::InvalidQuery)?;
    if !target.resume || c.execute(
        "UPDATE worker_control SET intent=NULL WHERE attempt_id=? AND intent='resume' AND safe=1",
        [id],
    )? != 1 || c.execute(
        "UPDATE lifecycle_worker_attempts SET state='prepared',version=version+1,error_code=NULL
         WHERE attempt_id=? AND state IN ('paused','waiting_permission','interrupted')", [id],
    )? != 1 || c.execute("UPDATE slice_cursor SET last_mission=? WHERE singleton=1",
                          [&target.ledger.mission])? != 1 {
        return Err(Error::InvalidQuery);
    }
    Ok(())
}

// A startup audit checks already prepared attempts too. Missing or changed
// prepared artifacts are never recreated; a preparing attempt may resume.
fn outstanding(db: &mut Connection, audit: bool) -> Result<Vec<Job>> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(
        "UPDATE slice_attempts SET state='needs_attention',error_code='project_unavailable'
         WHERE state!='needs_attention' AND build_id IN
            (SELECT build_id FROM build_authorizations WHERE state IN ('failed','interrupted'))",
        [],
    )?;
    let mut jobs = Vec::new();
    for id in ordered(&tx)? {
        let Lookup::Found(snapshot) = store::lookup(&tx, &id)? else {
            return Err(Error::InvalidQuery);
        };
        let Some(ledger) = store::ledger(&tx, &snapshot.build_id)? else {
            continue;
        };
        for s in snapshot.slices {
            if s.retired {
                continue;
            }
            // Once imported the Worker owns the tree. A real Worker HEAD can move off its pin.
            if store::installed(&tx)?
                && s.attempt.is_some()
                && tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM lifecycle_worker_attempts WHERE attempt_id=?)",
                    [s.attempt.as_ref().map(|a| &a.attempt_id)],
                    |r| r.get::<_, bool>(0),
                )?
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
                    generation: generation(&tx, &ledger.build)?,
                },
                attempt: s.attempt.ok_or(Error::InvalidQuery)?,
                prepared,
            });
        }
    }
    tx.commit()?;
    Ok(jobs)
}

impl Scheduler {
    async fn pass(&self, audit: bool, stop: &git::Stop) -> Result<()> {
        let signal = stop.clone();
        let jobs = self
            .store
            .db(move |db| {
                let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                if stopping(&signal) {
                    return Ok(Vec::new());
                }
                super::adjustment::advance(&tx)?;
                tx.commit()?;
                outstanding(db, audit)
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
            let skip = skipped.clone();
            let next = self
                .store
                .db(move |db| {
                    let tx = db.transaction()?;
                    candidate(&tx, &skip)
                })
                .await?;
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
                .db({
                    let stop = stop.clone();
                    move |db| {
                        if stopping(&stop) {
                            return Ok(None);
                        }
                        claim(db, &root, &target, &skip, &pin)
                    }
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
