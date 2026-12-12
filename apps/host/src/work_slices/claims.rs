//! Recompute the recommendation and compare the complete Build ledger under an
//! immediate transaction. A Git observation alone never entitles us to a slot.
use super::{
    WorkSlices, idle,
    store::{self, Attempt, Ledger, Lookup, Member},
    trees,
};
use crate::builds::git;
use rusqlite::{Connection, Error, Result, TransactionBehavior, params};
use sakti_scheduler::{Mission, SliceState, schedule};
use std::{collections::BTreeSet, path::Path};
use uuid::Uuid;

const CAPACITY: usize = 2;
type Skipped = BTreeSet<(String, String)>;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Candidate {
    pub ledger: Ledger,
    pub slice: String,
    pub project: String,
}

impl Candidate {
    pub fn member(&self) -> Option<&Member> {
        self.ledger.members.iter().find(|m| m.id == self.project)
    }
}

#[derive(Clone)]
pub(super) struct Job {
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

pub(super) fn candidate(c: &Connection, skip: &Skipped) -> Result<Option<Candidate>> {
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
        let ready = store::ledger(c, &snapshot.build_id)?.is_some();
        let mut slices = Vec::new();
        for s in snapshot.slices {
            let state = match s.state.as_str() {
                // A prepared attempt is held for a future Worker, never integrated.
                "prepared" | "preparing" => SliceState::Starting,
                "needs_attention" => SliceState::Failed,
                "pending"
                    if ready
                        && !skip.contains(&(
                            snapshot.build_id.clone(),
                            s.declaration.project_id.clone(),
                        )) =>
                {
                    SliceState::Pending
                }
                "pending" => SliceState::Paused,
                _ => return Err(Error::InvalidQuery),
            };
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
        .find(|s| s.declaration.id == grant.slice_id && s.attempt.is_none())
        .ok_or(Error::InvalidQuery)?;
    let ledger = store::ledger(c, &snapshot.build_id)?.ok_or(Error::InvalidQuery)?;
    let target = Candidate {
        ledger,
        slice: grant.slice_id,
        project: slice.declaration.project_id,
    };
    target.member().ok_or(Error::InvalidQuery)?;
    Ok(Some(target))
}

pub(super) fn claim(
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
            let prepared = s.state == "prepared";
            if s.state != "preparing" && !(prepared && audit) {
                continue;
            }
            jobs.push(Job {
                target: Candidate {
                    ledger: ledger.clone(),
                    slice: s.declaration.id,
                    project: s.declaration.project_id,
                },
                attempt: s.attempt.ok_or(Error::InvalidQuery)?,
                prepared,
            });
        }
    }
    tx.commit()?;
    Ok(jobs)
}

impl WorkSlices {
    async fn pass(&self, audit: bool, stop: &git::Stop) -> Result<()> {
        let jobs = self.store.db(move |db| outstanding(db, audit)).await?;
        for job in jobs {
            if *stop.borrow() {
                return Ok(());
            }
            self.prepare(job, stop).await?;
        }
        // A Project unavailable before pinning cannot produce a truthful
        // attempt. Skip it this pass only; don't consume capacity or the cursor.
        let mut skipped = Skipped::new();
        while !*stop.borrow() {
            let skip = skipped.clone();
            let next = self
                .store
                .db(move |db| {
                    let tx = db.transaction()?;
                    candidate(&tx, &skip)
                })
                .await?;
            let Some(target) = next else { break };
            let Ok(pin) = self.pin(&target, stop).await else {
                skipped.insert((target.ledger.build, target.project));
                continue;
            };
            if *stop.borrow() {
                break;
            }
            let root = self.store.0.clone();
            let skip = skipped.clone();
            let job = self
                .store
                .db(move |db| claim(db, &root, &target, &skip, &pin))
                .await?;
            if let Some(job) = job {
                self.prepare(job, stop).await?;
            }
        }
        Ok(())
    }

    pub(super) async fn pump(&self, stop: &git::Stop) {
        let mut audit = true;
        while !*stop.borrow() {
            match self.pass(audit, stop).await {
                Ok(()) => audit = false,
                Err(_) => tracing::warn!(event = "work_slice_claim_store_unavailable"),
            }
            idle(stop).await;
        }
    }
}
