//! The queue is an observation, never authority to act on a Worker. Every
//! transition re-reads the same durable identity under one IMMEDIATE lock.
use super::{FailureEvidence, wire};
use crate::{
    builds::git,
    lifecycle_contract::{AttemptKey, BuildKey, resolve_worker},
    work_slices::store::{self as slices, Lookup},
};
use rusqlite::{Connection, Error, OptionalExtension, Result, Row, TransactionBehavior, params};
use sakti_protocol::{
    AgentSelection, ProposalProject, SpecificationContent, SpecificationRevision,
};
use sha2::{Digest, Sha256};
use std::path::Path;
use uuid::Uuid;

pub(super) fn canonical(id: &str) -> bool {
    slices::uuid(id).as_deref() == Some(id)
}

// Match the execution guard using persisted records only. The Worker store's
// authorized() is private; do not open a Worker service (which reconciles rows).
fn authorized(db: &Connection, build: &BuildKey) -> Result<bool> {
    let Some(ledger) = slices::ledger(db, &build.build_id)? else {
        return Ok(false);
    };
    if ledger.mission != build.mission_id || ledger.revision != build.spec_revision {
        return Ok(false);
    }
    let Some((origin, source, content)) = db
        .query_row(
            "SELECT origin,source_turn_id,content FROM specify_revisions
             JOIN specify_approvals USING(mission_id,revision)
             WHERE mission_id=? AND revision=?",
            params![build.mission_id, build.spec_revision],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?
    else {
        return Ok(false);
    };
    let Ok(spec) = serde_json::from_str::<SpecificationRevision>(&ledger.specification) else {
        return Ok(false);
    };
    if spec.mission_id != build.mission_id
        || spec.revision != build.spec_revision
        || spec.source_turn_id != source
        || serde_json::to_value(spec.origin).ok() != Some(serde_json::Value::String(origin))
        || serde_json::from_str::<SpecificationContent>(&content)
            .ok()
            .as_ref()
            != Some(&spec.content)
    {
        return Ok(false);
    }
    for member in ledger.members {
        let Some((project, root, common)) = db
            .query_row(
                "SELECT m.project_json,p.root_path,p.common_dir FROM mission_members m
                 JOIN projects p USING(project_id) WHERE m.mission_id=? AND m.project_id=?",
                params![build.mission_id, member.id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?
        else {
            return Ok(false);
        };
        let Ok(project) = serde_json::from_str::<ProposalProject>(&project) else {
            return Ok(false);
        };
        let Ok(location) = serde_json::from_str::<git::Location>(&member.location) else {
            return Ok(false);
        };
        if project.project_id != member.id
            || project.base_branch != member.base_branch
            || location.root != Path::new(&root)
            || location.common != Path::new(&common)
        {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(crate) fn inspect(
    db: &Connection,
    build: &BuildKey,
    attempt: &AttemptKey,
) -> Result<Option<FailureEvidence>> {
    if db.is_autocommit() {
        let tx = db.unchecked_transaction()?;
        let result = evidence(&tx, build, attempt)?;
        tx.commit()?;
        return Ok(result);
    }
    evidence(db, build, attempt)
}

fn evidence(db: &Connection, build: &BuildKey, a: &AttemptKey) -> Result<Option<FailureEvidence>> {
    if build.build_id != a.build_id || !canonical(&a.attempt_id) || !authorized(db, build)? {
        return Ok(None);
    }
    let Lookup::Found(graph) = slices::lookup(db, &build.mission_id)? else {
        return Ok(None);
    };
    if graph.build_id != a.build_id || graph.graph_state != "ready" {
        return Ok(None);
    }
    let Some(item) = graph.slices.into_iter().find(|s| {
        s.state == "prepared"
            && s.attempt
                .as_ref()
                .is_some_and(|v| v.attempt_id == a.attempt_id)
    }) else {
        return Ok(None);
    };
    let d = item.slice();
    if d.id != a.slice_id
        || d.project_id != a.project_id
        || !wire::plain(&d.title)
        || d.depends_on.iter().any(|id| !wire::plain(id))
    {
        return Ok(None);
    }

    // A declaration alone is not evidence that prerequisites are still met.
    for dependency in &d.depends_on {
        if !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM lifecycle_integrations
             JOIN lifecycle_current_workers USING(attempt_id,build_id,slice_id,project_id)
             JOIN lifecycle_worker_attempts USING(attempt_id,build_id,slice_id,project_id)
             WHERE build_id=? AND slice_id=? AND state='completed')",
            params![a.build_id, dependency],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(None);
        }
    }

    // A terminal dispatched run normally has k.safe=0: that bit permits
    // *resumption*, not inspection. Require positive dispatch + process proof
    // or proven non-dispatch; never read a previous generation's output.
    let row = db.query_row(
        "SELECT w.error_code,k.selection_json,r.operation_id,
                CASE WHEN r.dispatch='dispatched' THEN r.output ELSE '' END
         FROM lifecycle_worker_attempts w
         JOIN lifecycle_current_workers x USING(attempt_id,build_id,slice_id,project_id)
         JOIN slice_attempts a USING(attempt_id,build_id,slice_id,project_id,base_commit,branch,path,directory_id)
         JOIN lifecycle_state s USING(build_id)
         JOIN worker_control k USING(attempt_id)
         JOIN worker_runs r USING(attempt_id)
         WHERE w.build_id=? AND w.slice_id=? AND w.attempt_id=? AND w.project_id=?
           AND w.state IN ('failed','needs_attention') AND a.state='prepared'
           AND w.error_code IN ('dirty_worktree','reply_too_large','protocol_error')
           AND r.error_code=w.error_code AND r.generation=w.version-1 AND r.reaped=1
           AND ((r.dispatch='dispatched' AND r.process_group IS NOT NULL)
                OR (r.dispatch='not_dispatched' AND k.safe=1 AND r.output=''))
           AND s.phase='build' AND s.resume_required=0 AND s.blocker IS NULL AND s.review_id IS NULL
           AND k.intent IS NULL AND k.checkpoint IS NULL AND k.permission_id IS NULL
           AND NOT EXISTS (SELECT 1 FROM worker_runs z WHERE z.attempt_id=w.attempt_id
               AND (z.generation>r.generation OR z.reaped=0 OR z.dispatch='unknown'))
           AND NOT EXISTS (SELECT 1 FROM lifecycle_completed_attempts c WHERE c.attempt_id=w.attempt_id)
           AND NOT EXISTS (SELECT 1 FROM lifecycle_integrations i
               WHERE i.build_id=w.build_id AND i.slice_id=w.slice_id)
           AND NOT EXISTS (SELECT 1 FROM worker_permissions p WHERE p.attempt_id=w.attempt_id
               AND (p.decision IS NULL OR p.applied_by IS NULL OR p.applied_by=r.operation_id))
           AND NOT EXISTS (SELECT 1 FROM worker_action_requests p
               LEFT JOIN worker_action_receipts t USING(permission_id,attempt_id,operation_id)
               WHERE p.attempt_id=w.attempt_id AND (p.disposition!='claimed' OR t.decision IS NULL
                  OR (p.operation_id=r.operation_id AND t.decision='allow')))",
        params![a.build_id, a.slice_id, a.attempt_id, a.project_id],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?,
                r.get::<_, String>(2)?, r.get::<_, String>(3)?)),
    ).optional()?;
    let Some((error_code, frozen, operation, output)) = row else {
        return Ok(None);
    };
    let (raw, leader) = slices::approved_selection(db, &build.mission_id)?;
    if !canonical(&operation)
        || (d.worker.is_none() && frozen != raw)
        || serde_json::from_str::<AgentSelection>(&frozen).ok()
            != Some(resolve_worker(d.worker.as_ref(), &leader))
    {
        return Ok(None);
    }
    Ok(Some(FailureEvidence {
        error_code,
        title: d.title,
        dependencies: d.depends_on,
        last_reply: wire::tail(&output),
    }))
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Job {
    pub(super) notice: String,
    pub(super) selection: AgentSelection,
    pub(super) evidence: FailureEvidence,
    pub(super) build: BuildKey,
    attempt: AttemptKey,
    worker_version: i64,
    phase_version: i64,
    run: RunIdentity,
    output_digest: [u8; 32],
}

#[derive(Clone, PartialEq, Eq)]
struct RunIdentity {
    operation: String,
    state: String,
    dispatch: String,
    reservation: slices::Attempt,
    group: Option<i64>,
    mode: String,
    round: u32,
}

fn keys(r: &Row<'_>) -> Result<(BuildKey, AttemptKey)> {
    Ok((
        BuildKey {
            mission_id: r.get(0)?,
            build_id: r.get(1)?,
            spec_revision: r.get(2)?,
        },
        AttemptKey {
            build_id: r.get(1)?,
            slice_id: r.get(3)?,
            project_id: r.get(4)?,
            attempt_id: r.get(5)?,
        },
    ))
}

// Bounded keyset pages: a permanently blocked failure cannot starve a later one.
pub(crate) fn scan(db: &mut Connection, after: &str) -> Result<Option<String>> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let rows = tx
        .prepare(
            "SELECT b.mission_id,w.build_id,b.revision,w.slice_id,w.project_id,w.attempt_id,
                w.version,s.version
         FROM lifecycle_current_workers x
         JOIN lifecycle_worker_attempts w USING(attempt_id,build_id,slice_id,project_id)
         JOIN lifecycle_state s USING(build_id)
         JOIN build_authorizations b USING(build_id)
         WHERE w.attempt_id>? AND w.state IN ('failed','needs_attention')
           AND w.error_code IN ('dirty_worktree','reply_too_large','protocol_error')
           AND s.phase='build' AND s.resume_required=0
           AND NOT EXISTS (SELECT 1 FROM worker_recovery_notices n WHERE n.attempt_id=w.attempt_id)
         ORDER BY w.attempt_id LIMIT 16",
        )?
        .query_map([after], |r| {
            Ok((keys(r)?, r.get::<_, i64>(6)?, r.get::<_, i64>(7)?))
        })?
        .collect::<Result<Vec<_>>>()?;
    let mut cursor = None;
    for ((b, a), worker, phase) in rows {
        cursor = Some(a.attempt_id.clone());
        if let Some(e) = super::inspect(&tx, &b, &a)? {
            tx.execute(
                "INSERT INTO worker_recovery_notices
                    (notice_id,attempt_id,worker_version,phase_version,error_code,state)
                 VALUES(?,?,?,?,?,'queued') ON CONFLICT(attempt_id) DO NOTHING",
                params![
                    Uuid::new_v4().to_string(),
                    a.attempt_id,
                    worker,
                    phase,
                    e.error_code
                ],
            )?;
        }
    }
    tx.commit()?;
    Ok(cursor)
}

// Only queued notices whose frozen authority is still exact may be claimed.
// This check is repeated after the call and, read-only, on GET.
pub(super) fn current(db: &Connection, notice: &str) -> Result<Option<Job>> {
    if !canonical(notice) {
        return Ok(None);
    }
    let row = db.query_row(
        "SELECT b.mission_id,w.build_id,b.revision,w.slice_id,w.project_id,w.attempt_id,
                n.worker_version,n.phase_version,r.operation_id,w.state,r.dispatch,
                a.base_commit,a.branch,a.path,a.directory_id,r.process_group,w.permission_mode,s.round
         FROM worker_recovery_notices n
         JOIN lifecycle_worker_attempts w USING(attempt_id)
         JOIN slice_attempts a USING(attempt_id,build_id,slice_id,project_id)
         JOIN build_authorizations b USING(build_id)
         JOIN lifecycle_state s USING(build_id)
         JOIN worker_runs r USING(attempt_id)
         WHERE n.notice_id=? AND n.worker_version=w.version AND n.phase_version=s.version
           AND n.error_code=w.error_code AND r.generation=w.version-1",
        [notice],
        |r| {
            let run = RunIdentity {
                operation: r.get(8)?,
                state: r.get(9)?,
                dispatch: r.get(10)?,
                reservation: slices::Attempt {
                    attempt_id: r.get(5)?,
                    base_commit: r.get(11)?,
                    branch: r.get(12)?,
                    path: r.get(13)?,
                    directory_id: r.get(14)?,
                    error_code: None,
                },
                group: r.get(15)?,
                mode: r.get(16)?,
                round: r.get(17)?,
            };
            Ok((keys(r)?, r.get::<_, i64>(6)?, r.get::<_, i64>(7)?, run))
        },
    ).optional()?;
    let Some(((build, attempt), worker_version, phase_version, run)) = row else {
        return Ok(None);
    };
    let Some(evidence) = super::inspect(db, &build, &attempt)? else {
        return Ok(None);
    };
    let (_, selection) = slices::approved_selection(db, &build.mission_id)?;
    // Detect changes even outside the sanitized suffix; no private text is
    // retained in the job or persisted by the outbox.
    let output_digest = db.query_row(
        "SELECT CAST(output AS BLOB) FROM worker_runs WHERE operation_id=? AND attempt_id=?",
        params![run.operation, attempt.attempt_id],
        |row| {
            let bytes: Vec<u8> = row.get(0)?;
            Ok(<[u8; 32]>::from(Sha256::digest(bytes)))
        },
    )?;
    Ok(Some(Job {
        notice: notice.to_owned(),
        selection,
        evidence,
        build,
        attempt,
        worker_version,
        phase_version,
        run,
        output_digest,
    }))
}

// A retry can commit while we create the private cwd after the claim. Take
// one final snapshot immediately before handing any data to the adapter.
pub(super) fn still_claimed(db: &mut Connection, job: &Job) -> Result<bool> {
    let tx = db.transaction()?;
    let claimed: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM worker_recovery_notices
         WHERE notice_id=? AND attempt_id=? AND state='dispatching')",
        params![job.notice, job.attempt.attempt_id],
        |r| r.get(0),
    )?;
    let valid = claimed && current(&tx, &job.notice)?.as_ref() == Some(job);
    tx.commit()?;
    Ok(valid)
}

pub(super) fn restart(db: &mut Connection) -> Result<()> {
    // Exactly once under the Host process lock, never on a poll or GET.
    db.execute(
        "UPDATE worker_recovery_notices SET state='unavailable' WHERE state='dispatching'",
        [],
    )?;
    Ok(())
}

pub(crate) fn claim(db: &mut Connection) -> Result<Option<Job>> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let next = tx
        .query_row(
            "SELECT n.notice_id FROM worker_recovery_notices n
         JOIN lifecycle_worker_attempts w USING(attempt_id)
         LEFT JOIN lifecycle_state s USING(build_id)
         WHERE n.state='queued' AND coalesce(s.resume_required,0)=0 ORDER BY n.seq LIMIT 1",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    let Some(id) = next else {
        return Ok(None);
    };
    let job = current(&tx, &id)?;
    let state = if job.is_some() {
        "dispatching"
    } else {
        "stale"
    };
    if tx.execute(
        "UPDATE worker_recovery_notices SET state=? WHERE notice_id=? AND state='queued'",
        params![state, id],
    )? != 1
    {
        return Err(Error::InvalidQuery);
    }
    tx.commit()?;
    Ok(job)
}

pub(super) fn publish(db: &mut Connection, job: &Job, advice: Option<&wire::Advice>) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (state, raw) = if current(&tx, &job.notice)?.as_ref() != Some(job) {
        ("stale", None)
    } else if let Some(value) = advice {
        (
            "ready",
            Some(serde_json::to_string(value).map_err(|_| Error::InvalidQuery)?),
        )
    } else {
        ("unavailable", None)
    };
    if tx.execute(
        "UPDATE worker_recovery_notices SET state=?,advice_json=?
         WHERE notice_id=? AND state='dispatching'",
        params![state, raw, job.notice],
    )? != 1
    {
        return Err(Error::InvalidQuery);
    }
    tx.commit()
}

#[derive(Debug)]
pub(super) enum ReadError {
    Mission,
    Slice,
    Attempt,
    Store,
    Invalid,
}

impl From<rusqlite::Error> for ReadError {
    fn from(_: rusqlite::Error) -> Self {
        Self::Store
    }
}

pub(super) fn read(
    db: &Connection,
    mid: &str,
    sid: &str,
    aid: String,
) -> std::result::Result<wire::Recovery, ReadError> {
    let graph = match slices::lookup(db, mid)? {
        Lookup::MissingMission => return Err(ReadError::Mission),
        Lookup::MissingBuild => return Err(ReadError::Slice),
        Lookup::Found(graph) => graph,
    };
    let Some(item) = graph.slices.into_iter().find(|s| s.slice().id == sid) else {
        return Err(ReadError::Slice);
    };
    let d = item.slice();
    // A reservation may predate materialization. Historical Workers remain in
    // the journal after a retry replaces both the binding and the reservation.
    if !item.attempt.is_some_and(|a| a.attempt_id == aid)
        && !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM lifecycle_worker_attempts
             WHERE build_id=? AND slice_id=? AND project_id=? AND attempt_id=?)",
            params![graph.build_id, sid, d.project_id, aid],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Err(ReadError::Attempt);
    }
    let row = db
        .query_row(
            "SELECT notice_id,state,
                CASE WHEN length(CAST(advice_json AS BLOB))<=32768 THEN advice_json END
         FROM worker_recovery_notices WHERE attempt_id=?",
            [&aid],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            },
        )
        .optional()?;
    let mut result = wire::Recovery {
        attempt_id: aid,
        state: "none",
        advice: None,
        assessment_attempts: Vec::new(),
    };
    if let Some((id, state, raw)) = row {
        result.assessment_attempts =
            crate::harnesses::toolkits::codemode::assessment::history(db, &id)?;
        result.state = match state.as_str() {
            "unavailable" => "unavailable",
            "stale" => "stale",
            _ if current(db, &id)?.is_none() => "stale",
            "queued" => "queued",
            "dispatching" => "dispatching",
            "ready" => {
                result.advice = Some(
                    raw.as_deref()
                        .and_then(wire::parse)
                        .ok_or(ReadError::Store)?,
                );
                "ready"
            }
            _ => return Err(ReadError::Store),
        };
    }
    Ok(result)
}
