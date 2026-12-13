//! Every authority comparison and its write share one IMMEDIATE transaction.
//! No transaction escapes this module or spans a subprocess.
use super::{Error, Res, git, leader, valid};
use crate::{
    builds::git::{branch, oid},
    lifecycle_contract::{AttemptKey, BuildKey, CompletedAttempt, IntegrationReceipt},
};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use sakti_protocol::{AgentSelection, SpecificationContent, SpecificationRevision};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
pub(super) struct Member {
    pub id: String,
    pub base_branch: String,
    pub base: String,
    pub branch: String,
    pub location: String,
    pub path: String,
    pub directory: String,
    pub projection: String,
}

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
pub(super) struct Build {
    pub key: BuildKey,
    pub spec: SpecificationRevision,
    pub selection: AgentSelection,
    pub members: Vec<Member>,
}

fn decode<T: serde::de::DeserializeOwned>(raw: &str) -> Res<T> {
    serde_json::from_str(raw).map_err(|_| Error::Storage)
}

pub(super) fn audit(c: &Connection, bid: &str) -> Res<Option<Build>> {
    let mut query = c.prepare(
        "SELECT b.mission_id,b.revision,b.specification,a.selection_json,
                s.origin,s.source_turn_id,s.content
           FROM build_authorizations b
           JOIN mission_approvals a USING(mission_id)
           JOIN mission_delivery_gate g USING(mission_id,build_id)
           JOIN specify_approvals v ON v.mission_id=b.mission_id AND v.revision=b.revision
           JOIN specify_revisions s ON s.mission_id=v.mission_id AND s.revision=v.revision
          WHERE b.build_id=? AND b.state='ready'
            AND g.approved_revision=b.revision AND g.spec_revision=b.revision
            AND NOT EXISTS (SELECT 1 FROM build_members m
                             WHERE m.build_id=b.build_id AND m.state!='ready')
            AND (SELECT count(*) FROM mission_members WHERE mission_id=b.mission_id)
                =(SELECT count(*) FROM build_members WHERE build_id=b.build_id)",
    )?;
    let mut rows = query.query([bid])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let key = BuildKey {
        mission_id: row.get(0)?,
        build_id: bid.into(),
        spec_revision: row.get(1)?,
    };
    let spec: SpecificationRevision = decode(&row.get::<_, String>(2)?)?;
    let selection = decode(&row.get::<_, String>(3)?)?;
    let approved: SpecificationContent = decode(&row.get::<_, String>(6)?)?;
    let origin = serde_json::to_value(spec.origin).map_err(|_| Error::Storage)?;
    if !valid(bid)
        || !valid(&key.mission_id)
        || spec.mission_id != key.mission_id
        || spec.revision != key.spec_revision
        || spec.content != approved
        || origin.as_str() != Some(row.get::<_, String>(4)?.as_str())
        || spec.source_turn_id != row.get::<_, Option<String>>(5)?
    {
        return Ok(None);
    }
    let mut q = c.prepare(
        "SELECT m.project_id,m.base_branch,m.base_commit,m.branch,m.location,m.path,
                m.directory_id,m.projection_id,a.project_id IS NOT NULL,a.project_json
           FROM build_members m LEFT JOIN mission_members a
             ON a.project_id=m.project_id AND a.mission_id=?1
          WHERE m.build_id=?2 ORDER BY m.project_id LIMIT 9",
    )?;
    let mut rows = q.query(params![key.mission_id, bid])?;
    let mut members = Vec::new();
    while let Some(r) = rows.next()? {
        let member = Member {
            id: r.get(0)?,
            base_branch: r.get(1)?,
            base: r.get(2)?,
            branch: r.get(3)?,
            location: r.get(4)?,
            path: r.get(5)?,
            directory: r.get(6)?,
            projection: r.get(7)?,
        };
        if !r.get::<_, bool>(8)?
            || !valid(&member.id)
            || !branch(&member.base_branch)
            || !oid(&member.base)
            || member.branch != format!("sakti/m/{}/{}", key.mission_id, member.id)
        {
            return Ok(None);
        }
        let project: serde_json::Value = decode(&r.get::<_, String>(9)?)?;
        if project["project_id"].as_str() != Some(member.id.as_str())
            || project["base_branch"].as_str() != Some(member.base_branch.as_str())
        {
            return Ok(None);
        }
        members.push(member);
    }
    Ok((1..=8).contains(&members.len()).then_some(Build {
        key,
        spec,
        selection,
        members,
    }))
}

pub(super) fn seed(c: &Connection, build: &str) -> Res<()> {
    c.execute(
        "INSERT OR IGNORE INTO lifecycle_state(build_id,phase,round,version)
               VALUES(?,'build',1,1)",
        [build],
    )?;
    Ok(())
}

pub(super) fn resume(db: &mut Connection, mission: &str, request: &str) -> Res<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM wi_resumes WHERE mission_id=? AND request_id=?)",
        [mission, request],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(());
    }
    let id: String = tx
        .query_row(
            "SELECT g.build_id FROM mission_delivery_gate g JOIN lifecycle_state s USING(build_id)
         WHERE g.mission_id=? AND s.resume_required=1",
            [mission],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(Error::Stale)?;
    audit(&tx, &id)?.ok_or(Error::Stale)?;
    tx.execute(
        "INSERT INTO wi_resumes VALUES(?,?,?)",
        params![mission, request, id],
    )?;
    tx.commit()?;
    Ok(())
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Evidence {
    pub build: Build,
    pub completed: CompletedAttempt,
    pub branch: String,
    pub path: String,
    pub directory: String,
    version: i64,
    round: u32,
    lifecycle_version: i64,
    pub last_receipt: Option<String>,
}

impl Evidence {
    pub fn member(&self) -> Option<&Member> {
        self.build
            .members
            .iter()
            .find(|m| m.id == self.completed.key.project_id)
    }
}

#[derive(Clone)]
pub(super) struct Plan {
    pub before: String,
    pub candidate: String,
}

#[derive(Clone)]
pub(super) struct Job {
    pub id: String,
    pub evidence: Evidence,
    pub plan: Option<Plan>,
    pub expected: Option<String>,
    pub recovery: bool,
}

fn key(row: &Row<'_>) -> rusqlite::Result<AttemptKey> {
    Ok(AttemptKey {
        build_id: row.get("build_id")?,
        slice_id: row.get("slice_id")?,
        attempt_id: row.get("attempt_id")?,
        project_id: row.get("project_id")?,
    })
}

fn observe(c: &Connection, attempt: &str, recovery: bool) -> Res<Option<Evidence>> {
    let mut q = c.prepare(
        "SELECT w.*,s.round,s.version AS lifecycle_version,
            (SELECT mission_commit FROM lifecycle_integrations i
              WHERE i.build_id=w.build_id AND i.project_id=w.project_id
              ORDER BY i.rowid DESC LIMIT 1) last_receipt
           FROM wi_current w JOIN lifecycle_state s USING(build_id)
          WHERE attempt_id=?1 AND winner IS NULL AND s.phase='build'
            AND (?2 OR s.resume_required=0)",
    )?;
    let mut rows = q.query(params![attempt, recovery])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let key = key(row)?;
    let Some(build) = audit(c, &key.build_id)? else {
        return Ok(None);
    };
    if !valid(attempt)
        || !build.members.iter().any(|m| m.id == key.project_id)
        || !(1..=64).contains(&key.slice_id.len())
        || !key
            .slice_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Ok(None);
    }
    Ok(Some(Evidence {
        build,
        completed: CompletedAttempt {
            key,
            base_commit: row.get("base_commit")?,
            result_commit: row.get("result_commit")?,
        },
        branch: row.get("branch")?,
        path: row.get("path")?,
        directory: row.get("directory_id")?,
        version: row.get("version")?,
        round: row.get("round")?,
        lifecycle_version: row.get("lifecycle_version")?,
        last_receipt: row.get("last_receipt")?,
    }))
}

fn exact(c: &Connection, job: &Job) -> Res<bool> {
    let Some(mut now) = observe(c, &job.evidence.completed.key.attempt_id, job.recovery)? else {
        return Ok(false);
    };
    // A boot park advances lifecycle version; it cannot change round, pins,
    // authorized scope, Worker identity or the last published Project receipt.
    if job.recovery {
        now.lifecycle_version = job.evidence.lifecycle_version;
    }
    Ok(now == job.evidence)
}

pub(super) fn claim(db: &mut Connection) -> Res<Option<Job>> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let recovery = tx
        .query_row(
            "SELECT operation_id,evidence,before_oid,candidate FROM wi_operations
          WHERE state='recovering' ORDER BY seq LIMIT 1",
            [],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    Plan {
                        before: r.get(2)?,
                        candidate: r.get(3)?,
                    },
                ))
            },
        )
        .optional()?;
    if let Some((id, raw, plan)) = recovery {
        let evidence = decode(&raw)?;
        tx.execute(
            "UPDATE wi_operations SET state='applying' WHERE operation_id=? AND state='recovering'",
            [&id],
        )?;
        tx.commit()?;
        return Ok(Some(Job {
            id,
            evidence,
            plan: Some(plan),
            expected: None,
            recovery: true,
        }));
    }
    // A journal with an unknown Git result fences later Project operations.
    // A conflict in the detached tree did not write the Mission ref.
    let next = tx.query_row(
        "SELECT w.attempt_id,w.build_id,w.expected_tip FROM wi_current w
           LEFT JOIN lifecycle_state s USING(build_id)
           JOIN lifecycle_completed_attempts c USING(attempt_id)
          WHERE w.winner IS NULL AND (s.phase IS NULL OR (s.phase='build' AND s.resume_required=0))
            AND (w.operation_id IS NULL OR w.expected_tip IS NOT NULL)
            AND NOT EXISTS (SELECT 1 FROM wi_operations q WHERE q.project_id=w.project_id
                AND (q.state IN ('checking','applying','recovering')
                    OR (q.state='needs_attention' AND q.candidate IS NOT NULL
                        AND q.attempt_id!=w.attempt_id AND NOT EXISTS (
                            SELECT 1 FROM lifecycle_integrations i WHERE i.attempt_id=q.attempt_id))))
          ORDER BY c.rowid LIMIT 1", [],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?)),
    ).optional()?;
    let Some((attempt, bid, expected)) = next else {
        return Ok(None);
    };
    audit(&tx, &bid)?.ok_or(Error::Stale)?;
    seed(&tx, &bid)?;
    let mut evidence = observe(&tx, &attempt, false)?.ok_or(Error::Stale)?;
    let mut stale = false;
    if expected.is_some() {
        // The HTTP preflight captured the complete authorized operation. Do
        // not silently substitute a changed attempt, scope or later round.
        let accepted: String = tx.query_row(
            "SELECT r.evidence FROM wi_retries r JOIN wi_current w ON w.operation_id=r.previous
             WHERE w.attempt_id=?",
            [&attempt],
            |r| r.get(0),
        )?;
        let frozen: Evidence = decode(&accepted)?;
        if frozen != evidence {
            stale = true;
            evidence = frozen;
        }
    }
    let id = Uuid::new_v4().to_string();
    let raw = serde_json::to_string(&evidence).map_err(|_| Error::Storage)?;
    let k = &evidence.completed.key;
    tx.execute(
        "INSERT INTO wi_operations(operation_id,build_id,slice_id,project_id,attempt_id,evidence,state)
         VALUES(?,?,?,?,?,?,'checking')",
        params![id, bid, k.slice_id, k.project_id, attempt, raw],
    )?;
    let job = Job {
        id,
        evidence,
        plan: None,
        expected,
        recovery: false,
    };
    if stale {
        mark(&tx, &job, "needs_attention", None, "stale_state")?;
    }
    tx.commit()?;
    Ok((!stale).then_some(job))
}

fn mark(c: &Connection, job: &Job, state: &str, before: Option<&str>, code: &str) -> Res<()> {
    if c.execute(
        "UPDATE wi_operations SET state=?1,before_oid=coalesce(before_oid,?2),error_code=?3
         WHERE operation_id=?4 AND state=?5",
        params![
            state,
            before,
            code,
            job.id,
            if job.plan.is_some() {
                "applying"
            } else {
                "checking"
            }
        ],
    )? != 1
    {
        return Err(Error::Stale);
    }
    Ok(())
}

pub(super) fn block(db: &mut Connection, job: &Job, failure: git::Failure) -> Res<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !exact(&tx, job)? {
        mark(&tx, job, "needs_attention", None, "stale_state")?;
    } else if let git::Failure::Conflict(before) = failure {
        mark(&tx, job, "conflict", Some(&before), "integration_conflict")?;
        leader::enqueue(
            &tx,
            &job.evidence.build,
            &job.evidence.completed.key.project_id,
            "integration_conflict",
            &job.id,
        )?;
    } else {
        mark(&tx, job, "needs_attention", None, "worktree_changed")?;
    }
    tx.commit()?;
    Ok(())
}

pub(super) fn intent(db: &mut Connection, job: &Job) -> Res<bool> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let p = job.plan.as_ref().ok_or(Error::Storage)?;
    let ok = exact(&tx, job)?;
    if ok {
        if tx.execute(
            "UPDATE wi_operations SET state='applying',before_oid=?,candidate=?
             WHERE operation_id=? AND state='checking'",
            params![p.before, p.candidate, job.id],
        )? != 1
        {
            return Err(Error::Stale);
        }
    } else {
        tx.execute(
            "UPDATE wi_operations SET state='needs_attention',error_code='stale_state'
                    WHERE operation_id=? AND state='checking'",
            [&job.id],
        )?;
    }
    tx.commit()?;
    Ok(ok)
}

pub(super) fn finish(db: &mut Connection, job: &Job, proven: bool) -> Res<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let p = job.plan.as_ref().ok_or(Error::Storage)?;
    let k = &job.evidence.completed.key;
    if !exact(&tx, job)? {
        mark(&tx, job, "needs_attention", None, "stale_state")?;
    } else if !proven {
        mark(&tx, job, "needs_attention", None, "unproven_result")?;
    } else {
        if tx.execute(
            "UPDATE wi_operations SET state='integrated'
             WHERE operation_id=? AND state='applying' AND before_oid=? AND candidate=? AND attempt_id=?",
            params![job.id, p.before, p.candidate, k.attempt_id],
        )? != 1 {
            return Err(Error::Stale);
        }
        if tx.execute(
            "INSERT INTO lifecycle_integrations
            (build_id,slice_id,project_id,attempt_id,previous_mission_commit,mission_commit)
            VALUES(?,?,?,?,?,?)",
            params![
                k.build_id,
                k.slice_id,
                k.project_id,
                k.attempt_id,
                p.before,
                p.candidate
            ],
        )? != 1
        {
            return Err(Error::Stale);
        }
    }
    tx.commit()?;
    Ok(())
}

#[derive(Serialize)]
pub(super) struct Entry {
    attempt: AttemptKey,
    state: &'static str,
    receipt: Option<IntegrationReceipt>,
    error_code: Option<String>,
}

fn mission_exists(c: &Connection, mission: &str) -> Res<()> {
    c.query_row(
        "SELECT 1 FROM mission_approvals WHERE mission_id=?",
        [mission],
        |_| Ok(()),
    )
    .optional()?
    .ok_or(Error::MissingMission)
}

pub(super) fn snapshot(db: &mut Connection, mission: &str) -> Res<Vec<Entry>> {
    let tx = db.transaction()?;
    mission_exists(&tx, mission)?;
    let mut q = tx.prepare("SELECT * FROM wi_current WHERE mission_id=? ORDER BY slice_id")?;
    let mut rows = q.query([mission])?;
    let mut entries = Vec::new();
    while let Some(row) = rows.next()? {
        let attempt = key(row)?;
        let winner = row.get::<_, Option<String>>("winner")?;
        let receipt = if winner.as_ref() == Some(&attempt.attempt_id) {
            Some(IntegrationReceipt {
                key: attempt.clone(),
                previous_mission_commit: row.get("previous_mission_commit")?,
                mission_commit: row.get("mission_commit")?,
            })
        } else {
            None
        };
        let status = row.get::<_, Option<String>>("status")?;
        let state = if receipt.is_some() {
            "integrated"
        } else if winner.is_some() {
            "needs_attention"
        } else if row.get::<_, Option<String>>("expected_tip")?.is_some() {
            "pending"
        } else {
            match status.as_deref() {
                None => "pending",
                Some("checking" | "applying" | "recovering") => "applying",
                Some("conflict") => "conflict",
                _ => "needs_attention",
            }
        };
        let error_code = match state {
            "conflict" | "needs_attention" => Some(
                row.get::<_, Option<String>>("failure")?
                    .unwrap_or_else(|| "stale_state".into()),
            ),
            _ => None,
        };
        entries.push(Entry {
            attempt,
            state,
            receipt,
            error_code,
        });
    }
    Ok(entries)
}

#[derive(PartialEq, Eq)]
pub(super) struct Retry {
    pub evidence: Evidence,
    pub before: Option<String>,
    pub uncertain: bool,
    previous: String,
}

fn retry(c: &Connection, mission: &str, attempt: &str, request: &str) -> Res<Option<Retry>> {
    mission_exists(c, mission)?;
    if let Some(saved) = c.query_row(
        "SELECT o.attempt_id FROM wi_retries r JOIN wi_operations o ON o.operation_id=r.previous
          WHERE r.mission_id=? AND r.request_id=?", [mission, request], |r| r.get::<_, String>(0)
    ).optional()? {
        return if saved == attempt { Ok(None) } else { Err(Error::Conflict) };
    }
    c.query_row(
        "SELECT 1 FROM lifecycle_worker_attempts a JOIN build_authorizations b USING(build_id)
                 WHERE a.attempt_id=? AND b.mission_id=?",
        [attempt, mission],
        |_| Ok(()),
    )
    .optional()?
    .ok_or(Error::MissingAttempt)?;
    let evidence = observe(c, attempt, false)?.ok_or(Error::Stale)?;
    let (previous, before, uncertain, raw) = c.query_row(
        "SELECT q.operation_id,q.before_oid,q.candidate IS NOT NULL,q.evidence FROM wi_current w
         JOIN wi_operations q USING(operation_id)
         WHERE w.attempt_id=? AND w.expected_tip IS NULL AND q.state IN ('conflict','needs_attention')",
        [attempt], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, String>(3)?)),
    ).optional()?.ok_or(Error::Stale)?;
    let mut frozen: Evidence = decode(&raw)?;
    frozen.lifecycle_version = evidence.lifecycle_version;
    frozen.last_receipt.clone_from(&evidence.last_receipt);
    if frozen != evidence {
        return Err(Error::Stale);
    }
    Ok(Some(Retry {
        evidence,
        before,
        uncertain,
        previous,
    }))
}

pub(super) fn probe(db: &mut Connection, m: &str, a: &str, r: &str) -> Res<Option<Retry>> {
    let tx = db.transaction()?;
    retry(&tx, m, a, r)
}

pub(super) fn accept(db: &mut Connection, check: &Retry, request: &str, tip: &str) -> Res<bool> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mission = &check.evidence.build.key.mission_id;
    let attempt = &check.evidence.completed.key.attempt_id;
    let Some(now) = retry(&tx, mission, attempt, request)? else {
        return Ok(false);
    };
    if now != *check {
        return Err(Error::Stale);
    }
    let raw = serde_json::to_string(&check.evidence).map_err(|_| Error::Storage)?;
    tx.execute(
        "INSERT INTO wi_retries VALUES(?,?,?,?,?)",
        params![mission, request, check.previous, tip, raw],
    )?;
    tx.commit()?;
    Ok(true)
}

// Recheck just before each potentially visible Git write. The durable intent
// remains the recovery boundary; neither transaction spans the Git command.
pub(super) fn authorized(db: &mut Connection, job: &Job) -> Res<bool> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let plan = job.plan.as_ref().ok_or(Error::Storage)?;
    let owner = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM wi_operations WHERE operation_id=? AND state='applying'
             AND attempt_id=? AND before_oid=? AND candidate=?)",
        params![
            job.id,
            job.evidence.completed.key.attempt_id,
            plan.before,
            plan.candidate
        ],
        |r| r.get::<_, bool>(0),
    )?;
    Ok(owner && exact(&tx, job)?)
}
