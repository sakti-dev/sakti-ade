//! The queue is an observation, never authority to act on a Worker. Every
//! transition re-reads the same durable identity under one IMMEDIATE lock.
use super::{FailureEvidence, wire};
use crate::{
    builds::git,
    lifecycle_contract::{AttemptKey, BuildKey, resolve_worker},
    work_slices::store::{self as slices, Lookup},
};
use reylo::sqlx::{self, Connection as _, Row as _, SqliteConnection};
use sakti_protocol::{
    AgentSelection, ProposalProject, SpecificationContent, SpecificationRevision,
};
use sha2::{Digest, Sha256};
use std::path::Path;
use uuid::Uuid;

const SPEC_QUERY: &str = "SELECT origin,source_turn_id,content FROM specify_revisions
             JOIN specify_approvals USING(mission_id,revision)
             WHERE mission_id=? AND revision=?";
const MEMBER_QUERY: &str = "SELECT m.project_json,p.root_path,p.common_dir FROM mission_members m
                 JOIN projects p USING(project_id) WHERE m.mission_id=? AND m.project_id=?";
const DEPENDENCY_EXISTS_QUERY: &str = "SELECT EXISTS(SELECT 1 FROM lifecycle_integrations
             JOIN lifecycle_current_workers USING(attempt_id,build_id,slice_id,project_id)
             JOIN lifecycle_worker_attempts USING(attempt_id,build_id,slice_id,project_id)
             WHERE build_id=? AND slice_id=? AND state='completed')";
const EVIDENCE_QUERY: &str = "SELECT w.error_code,k.selection_json,r.operation_id,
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
                  OR (p.operation_id=r.operation_id AND t.decision='allow')))";
const SCAN_QUERY: &str =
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
         ORDER BY w.attempt_id LIMIT 16";
const INSERT_NOTICE_QUERY: &str = "INSERT INTO worker_recovery_notices
                    (notice_id,attempt_id,worker_version,phase_version,error_code,state)
                 VALUES(?,?,?,?,?,'queued') ON CONFLICT(attempt_id) DO NOTHING";
const CURRENT_QUERY: &str = "SELECT b.mission_id,w.build_id,b.revision,w.slice_id,w.project_id,w.attempt_id,
                n.worker_version,n.phase_version,r.operation_id,w.state,r.dispatch,
                a.base_commit,a.branch,a.path,a.directory_id,r.process_group,w.permission_mode,s.round
         FROM worker_recovery_notices n
         JOIN lifecycle_worker_attempts w USING(attempt_id)
         JOIN slice_attempts a USING(attempt_id,build_id,slice_id,project_id)
         JOIN build_authorizations b USING(build_id)
         JOIN lifecycle_state s USING(build_id)
         JOIN worker_runs r USING(attempt_id)
         WHERE n.notice_id=? AND n.worker_version=w.version AND n.phase_version=s.version
           AND n.error_code=w.error_code AND r.generation=w.version-1";
const OUTPUT_DIGEST_QUERY: &str =
    "SELECT CAST(output AS BLOB) FROM worker_runs WHERE operation_id=? AND attempt_id=?";
const STILL_CLAIMED_QUERY: &str = "SELECT EXISTS(SELECT 1 FROM worker_recovery_notices
         WHERE notice_id=? AND attempt_id=? AND state='dispatching')";
const RESTART_QUERY: &str =
    "UPDATE worker_recovery_notices SET state='unavailable' WHERE state='dispatching'";
const CLAIM_NEXT_QUERY: &str = "SELECT n.notice_id FROM worker_recovery_notices n
         JOIN lifecycle_worker_attempts w USING(attempt_id)
         LEFT JOIN lifecycle_state s USING(build_id)
         WHERE n.state='queued' AND coalesce(s.resume_required,0)=0 ORDER BY n.seq LIMIT 1";
const CLAIM_UPDATE_QUERY: &str =
    "UPDATE worker_recovery_notices SET state=? WHERE notice_id=? AND state='queued'";
const PUBLISH_UPDATE_QUERY: &str = "UPDATE worker_recovery_notices SET state=?,advice_json=?
         WHERE notice_id=? AND state='dispatching'";
const ATTEMPT_EXISTS_QUERY: &str = "SELECT EXISTS(SELECT 1 FROM lifecycle_worker_attempts
             WHERE build_id=? AND slice_id=? AND project_id=? AND attempt_id=?)";
const NOTICE_ROW_QUERY: &str = "SELECT notice_id,state,
                CASE WHEN length(CAST(advice_json AS BLOB))<=32768 THEN advice_json END
         FROM worker_recovery_notices WHERE attempt_id=?";

fn to_u32(value: i64) -> sqlx::Result<u32> {
    u32::try_from(value).map_err(|error| sqlx::Error::Decode(Box::new(error)))
}

fn invalid_query() -> sqlx::Error {
    sqlx::Error::Protocol("Invalid worker recovery query".into())
}

pub(super) fn canonical(id: &str) -> bool {
    slices::uuid(id).as_deref() == Some(id)
}

// Match the execution guard using persisted records only. The Worker store's
// authorized() is private; do not open a Worker service (which reconciles rows).
async fn authorized_sqlx(db: &mut SqliteConnection, build: &BuildKey) -> sqlx::Result<bool> {
    let Some(ledger) = slices::ledger_sqlx(&mut *db, &build.build_id).await? else {
        return Ok(false);
    };
    if ledger.mission != build.mission_id || ledger.revision != build.spec_revision {
        return Ok(false);
    }
    let Some((origin, source, content)): Option<(String, Option<String>, String)> =
        sqlx::query_as(SPEC_QUERY)
            .bind(&build.mission_id)
            .bind(i64::from(build.spec_revision))
            .fetch_optional(&mut *db)
            .await?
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
        let Some((project, root, common)): Option<(String, String, String)> =
            sqlx::query_as(MEMBER_QUERY)
                .bind(&build.mission_id)
                .bind(&member.id)
                .fetch_optional(&mut *db)
                .await?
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

#[cfg(test)]
#[allow(
    dead_code,
    reason = "Used by the standalone worker_recovery_service integration test"
)]
pub(crate) async fn inspect_sqlx(
    db: &mut SqliteConnection,
    build: &BuildKey,
    attempt: &AttemptKey,
) -> sqlx::Result<Option<FailureEvidence>> {
    let mut tx = db.begin().await?;
    let result = evidence_sqlx(&mut tx, build, attempt).await?;
    tx.commit().await?;
    Ok(result)
}

async fn evidence_sqlx(
    db: &mut SqliteConnection,
    build: &BuildKey,
    a: &AttemptKey,
) -> sqlx::Result<Option<FailureEvidence>> {
    if build.build_id != a.build_id
        || !canonical(&a.attempt_id)
        || !authorized_sqlx(&mut *db, build).await?
    {
        return Ok(None);
    }
    let Lookup::Found(graph) = slices::lookup_sqlx(&mut *db, &build.mission_id).await? else {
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
        if !sqlx::query_scalar::<_, bool>(DEPENDENCY_EXISTS_QUERY)
            .bind(&a.build_id)
            .bind(dependency)
            .fetch_one(&mut *db)
            .await?
        {
            return Ok(None);
        }
    }

    // A terminal dispatched run normally has k.safe=0: that bit permits
    // *resumption*, not inspection. Require positive dispatch + process proof
    // or proven non-dispatch; never read a previous generation's output.
    let row: Option<(String, String, String, String)> = sqlx::query_as(EVIDENCE_QUERY)
        .bind(&a.build_id)
        .bind(&a.slice_id)
        .bind(&a.attempt_id)
        .bind(&a.project_id)
        .fetch_optional(&mut *db)
        .await?;
    let Some((error_code, frozen, operation, output)) = row else {
        return Ok(None);
    };
    let (raw, leader) = slices::approved_selection_sqlx(&mut *db, &build.mission_id).await?;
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

// Bounded keyset pages: a permanently blocked failure cannot starve a later one.
pub(crate) async fn scan_sqlx(
    db: &mut SqliteConnection,
    after: &str,
) -> sqlx::Result<Option<String>> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    type ScanRow = (String, String, i64, String, String, String, i64, i64);
    let rows: Vec<ScanRow> = sqlx::query_as(SCAN_QUERY)
        .bind(after)
        .fetch_all(&mut *tx)
        .await?;
    let mut cursor = None;
    for (mission_id, build_id, spec_revision, slice_id, project_id, attempt_id, worker, phase) in
        rows
    {
        let b = BuildKey {
            mission_id,
            build_id: build_id.clone(),
            spec_revision: to_u32(spec_revision)?,
        };
        let a = AttemptKey {
            build_id,
            slice_id,
            project_id,
            attempt_id,
        };
        cursor = Some(a.attempt_id.clone());
        if let Some(e) = evidence_sqlx(&mut tx, &b, &a).await? {
            sqlx::query(INSERT_NOTICE_QUERY)
                .bind(Uuid::new_v4().to_string())
                .bind(&a.attempt_id)
                .bind(worker)
                .bind(phase)
                .bind(&e.error_code)
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    Ok(cursor)
}

// Only queued notices whose frozen authority is still exact may be claimed.
// This check is repeated after the call and, read-only, on GET.
pub(super) async fn current_sqlx(
    db: &mut SqliteConnection,
    notice: &str,
) -> sqlx::Result<Option<Job>> {
    if !canonical(notice) {
        return Ok(None);
    }
    let Some(row) = sqlx::query(CURRENT_QUERY)
        .bind(notice)
        .fetch_optional(&mut *db)
        .await?
    else {
        return Ok(None);
    };
    let build_id: String = row.try_get(1)?;
    let attempt_id: String = row.try_get(5)?;
    let build = BuildKey {
        mission_id: row.try_get(0)?,
        build_id: build_id.clone(),
        spec_revision: to_u32(row.try_get(2)?)?,
    };
    let attempt = AttemptKey {
        build_id,
        slice_id: row.try_get(3)?,
        project_id: row.try_get(4)?,
        attempt_id: attempt_id.clone(),
    };
    let worker_version: i64 = row.try_get(6)?;
    let phase_version: i64 = row.try_get(7)?;
    let run = RunIdentity {
        operation: row.try_get(8)?,
        state: row.try_get(9)?,
        dispatch: row.try_get(10)?,
        reservation: slices::Attempt {
            attempt_id,
            base_commit: row.try_get(11)?,
            branch: row.try_get(12)?,
            path: row.try_get(13)?,
            directory_id: row.try_get(14)?,
            error_code: None,
        },
        group: row.try_get(15)?,
        mode: row.try_get(16)?,
        round: to_u32(row.try_get(17)?)?,
    };
    let Some(evidence) = evidence_sqlx(&mut *db, &build, &attempt).await? else {
        return Ok(None);
    };
    let (_, selection) = slices::approved_selection_sqlx(&mut *db, &build.mission_id).await?;
    // Detect changes even outside the sanitized suffix; no private text is
    // retained in the job or persisted by the outbox.
    let bytes: Vec<u8> = sqlx::query_scalar(OUTPUT_DIGEST_QUERY)
        .bind(&run.operation)
        .bind(&attempt.attempt_id)
        .fetch_one(&mut *db)
        .await?;
    let output_digest = <[u8; 32]>::from(Sha256::digest(bytes));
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
pub(super) async fn still_claimed_sqlx(db: &mut SqliteConnection, job: &Job) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    let claimed: bool = sqlx::query_scalar(STILL_CLAIMED_QUERY)
        .bind(&job.notice)
        .bind(&job.attempt.attempt_id)
        .fetch_one(&mut *tx)
        .await?;
    let valid = if claimed {
        current_sqlx(&mut tx, &job.notice).await?.as_ref() == Some(job)
    } else {
        false
    };
    tx.commit().await?;
    Ok(valid)
}

pub(super) async fn restart_sqlx(db: &mut SqliteConnection) -> sqlx::Result<()> {
    // Exactly once under the Host process lock, never on a poll or GET.
    sqlx::query(RESTART_QUERY).execute(db).await?;
    Ok(())
}

pub(crate) async fn claim_sqlx(db: &mut SqliteConnection) -> sqlx::Result<Option<Job>> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let next: Option<String> = sqlx::query_scalar(CLAIM_NEXT_QUERY)
        .fetch_optional(&mut *tx)
        .await?;
    let Some(id) = next else {
        return Ok(None);
    };
    let job = current_sqlx(&mut tx, &id).await?;
    let state = if job.is_some() {
        "dispatching"
    } else {
        "stale"
    };
    if sqlx::query(CLAIM_UPDATE_QUERY)
        .bind(state)
        .bind(&id)
        .execute(&mut *tx)
        .await?
        .rows_affected()
        != 1
    {
        return Err(invalid_query());
    }
    tx.commit().await?;
    Ok(job)
}

pub(super) async fn publish_sqlx(
    db: &mut SqliteConnection,
    job: &Job,
    advice: Option<&wire::Advice>,
) -> sqlx::Result<()> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let (state, raw) = if current_sqlx(&mut tx, &job.notice).await?.as_ref() != Some(job) {
        ("stale", None)
    } else if let Some(value) = advice {
        (
            "ready",
            Some(serde_json::to_string(value).map_err(|_| invalid_query())?),
        )
    } else {
        ("unavailable", None)
    };
    if sqlx::query(PUBLISH_UPDATE_QUERY)
        .bind(state)
        .bind(raw)
        .bind(&job.notice)
        .execute(&mut *tx)
        .await?
        .rows_affected()
        != 1
    {
        return Err(invalid_query());
    }
    tx.commit().await
}

#[derive(Debug)]
pub(super) enum ReadError {
    Mission,
    Slice,
    Attempt,
    Store,
    Invalid,
}

impl From<sqlx::Error> for ReadError {
    fn from(_: sqlx::Error) -> Self {
        Self::Store
    }
}

pub(super) async fn read(
    db: &mut SqliteConnection,
    mid: &str,
    sid: &str,
    aid: String,
) -> std::result::Result<wire::Recovery, ReadError> {
    let graph = match slices::lookup_sqlx(&mut *db, mid).await? {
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
        && !sqlx::query_scalar::<_, bool>(ATTEMPT_EXISTS_QUERY)
            .bind(&graph.build_id)
            .bind(sid)
            .bind(&d.project_id)
            .bind(&aid)
            .fetch_one(&mut *db)
            .await?
    {
        return Err(ReadError::Attempt);
    }
    let row: Option<(String, String, Option<String>)> = sqlx::query_as(NOTICE_ROW_QUERY)
        .bind(&aid)
        .fetch_optional(&mut *db)
        .await?;
    let mut result = wire::Recovery {
        attempt_id: aid,
        state: "none",
        advice: None,
        assessment_attempts: Vec::new(),
    };
    if let Some((id, state, raw)) = row {
        result.assessment_attempts =
            crate::harnesses::toolkits::codemode::assessment::history_sqlx(&mut *db, &id).await?;
        result.state = match state.as_str() {
            "unavailable" => "unavailable",
            "stale" => "stale",
            _ if current_sqlx(&mut *db, &id).await?.is_none() => "stale",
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
