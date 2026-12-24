//! Every authority comparison and its write share one IMMEDIATE transaction.
//! No transaction escapes this module or spans a subprocess.
use super::{Error, Res, git, leader, valid};
use crate::{
    builds::git::{branch, oid},
    lifecycle_contract::{AttemptKey, BuildKey, CompletedAttempt, IntegrationReceipt},
};
use reylo::sqlx::{self, Connection as _, Row as _, SqliteConnection};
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

const AUDIT_BUILD: &str = "SELECT b.mission_id,b.revision,b.specification,a.selection_json,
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
                =(SELECT count(*) FROM build_members WHERE build_id=b.build_id)";
const AUDIT_MEMBERS: &str =
    "SELECT m.project_id,m.base_branch,m.base_commit,m.branch,m.location,m.path,
                m.directory_id,a.project_id IS NOT NULL,a.project_json
           FROM build_members m LEFT JOIN mission_members a
             ON a.project_id=m.project_id AND a.mission_id=?1
          WHERE m.build_id=?2 ORDER BY m.project_id LIMIT 9";

type BuildRow = (String, u32, String, String, String, Option<String>, String);
type MemberRow = (
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    bool,
    Option<String>,
);

pub(super) async fn audit(db: &mut SqliteConnection, bid: &str) -> Res<Option<Build>> {
    let row = sqlx::query_as(AUDIT_BUILD)
        .bind(bid)
        .fetch_optional(&mut *db)
        .await?;
    let Some(row) = row else { return Ok(None) };
    let Some(mut build) = audit_build(bid, row)? else {
        return Ok(None);
    };
    let members = sqlx::query_as(AUDIT_MEMBERS)
        .bind(&build.key.mission_id)
        .bind(bid)
        .fetch_all(db)
        .await?;
    for row in members {
        let Some(member) = audit_member(&build.key.mission_id, row)? else {
            return Ok(None);
        };
        build.members.push(member);
    }
    Ok((1..=8).contains(&build.members.len()).then_some(build))
}

fn audit_build(
    build_id: &str,
    (mission_id, spec_revision, raw_spec, raw_selection, approved_origin, source_turn_id, content): BuildRow,
) -> Res<Option<Build>> {
    let spec: SpecificationRevision = decode(&raw_spec)?;
    let selection = decode(&raw_selection)?;
    let approved: SpecificationContent = decode(&content)?;
    let origin = serde_json::to_value(spec.origin).map_err(|_| Error::Storage)?;
    if !valid(build_id)
        || !valid(&mission_id)
        || spec.mission_id != mission_id
        || spec.revision != spec_revision
        || spec.content != approved
        || origin.as_str() != Some(approved_origin.as_str())
        || spec.source_turn_id != source_turn_id
    {
        return Ok(None);
    }
    Ok(Some(Build {
        key: BuildKey {
            mission_id,
            build_id: build_id.into(),
            spec_revision,
        },
        spec,
        selection,
        members: Vec::new(),
    }))
}

fn audit_member(
    mission: &str,
    (id, base_branch, base, name, location, path, directory, approved, project): MemberRow,
) -> Res<Option<Member>> {
    if !approved
        || !valid(&id)
        || !branch(&base_branch)
        || !oid(&base)
        || name != format!("sakti/m/{mission}/{id}")
    {
        return Ok(None);
    }
    let project: serde_json::Value = decode(project.as_deref().ok_or(Error::Storage)?)?;
    if project["project_id"].as_str() != Some(id.as_str())
        || project["base_branch"].as_str() != Some(base_branch.as_str())
    {
        return Ok(None);
    }
    Ok(Some(Member {
        id,
        base_branch,
        base,
        branch: name,
        location,
        path,
        directory,
    }))
}

pub(super) async fn resume(db: &mut SqliteConnection, mission: &str, request: &str) -> Res<()> {
    if sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM wi_resumes WHERE mission_id=? AND request_id=?)",
    )
    .bind(mission)
    .bind(request)
    .fetch_one(&mut *db)
    .await?
    {
        return Ok(());
    }
    let id: String = sqlx::query_scalar(
        "SELECT g.build_id FROM mission_delivery_gate g JOIN lifecycle_state s USING(build_id)
         WHERE g.mission_id=? AND s.resume_required=1",
    )
    .bind(mission)
    .fetch_optional(&mut *db)
    .await?
    .ok_or(Error::Stale)?;
    audit(db, &id).await?.ok_or(Error::Stale)?;
    sqlx::query("INSERT INTO wi_resumes VALUES(?,?,?)")
        .bind(mission)
        .bind(request)
        .bind(id)
        .execute(db)
        .await?;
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
    #[serde(default)]
    pub direct: bool,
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

async fn observe(
    db: &mut SqliteConnection,
    attempt: &str,
    recovery: bool,
) -> Res<Option<Evidence>> {
    let row = sqlx::query(
        "SELECT w.*,s.round,s.version AS lifecycle_version,
            (SELECT mission_commit FROM lifecycle_integrations i
              WHERE i.build_id=w.build_id AND i.project_id=w.project_id
              ORDER BY i.rowid DESC LIMIT 1) last_receipt
           FROM wi_current w JOIN lifecycle_state s USING(build_id)
          WHERE attempt_id=?1 AND winner IS NULL AND s.phase='build'
            AND (?2 OR s.resume_required=0)",
    )
    .bind(attempt)
    .bind(recovery)
    .fetch_optional(&mut *db)
    .await?;
    let Some(row) = row else { return Ok(None) };
    let key = AttemptKey {
        build_id: row.try_get("build_id")?,
        slice_id: row.try_get("slice_id")?,
        attempt_id: row.try_get("attempt_id")?,
        project_id: row.try_get("project_id")?,
    };
    let Some(build) = audit(db, &key.build_id).await? else {
        return Ok(None);
    };
    if !valid(attempt)
        || !build
            .members
            .iter()
            .any(|member| member.id == key.project_id)
        || !(1..=64).contains(&key.slice_id.len())
        || !key
            .slice_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return Ok(None);
    }
    let branch: String = row.try_get("branch")?;
    let direct = key.slice_id == "builder"
        && branch == format!("sakti/m/{}/{}", build.key.mission_id, key.project_id);
    if direct
        && !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM orchestration_approvals a
             JOIN build_authorizations b USING(mission_id,revision)
             JOIN orchestration_handoffs h USING(build_id)
             WHERE b.build_id=? AND a.mode='seq' AND h.step_id='builder')",
        )
        .bind(&key.build_id)
        .fetch_one(&mut *db)
        .await?
    {
        return Ok(None);
    }
    Ok(Some(Evidence {
        build,
        completed: CompletedAttempt {
            key,
            base_commit: row.try_get("base_commit")?,
            result_commit: row.try_get("result_commit")?,
        },
        branch,
        path: row.try_get("path")?,
        directory: row.try_get("directory_id")?,
        version: row.try_get("version")?,
        round: row.try_get("round")?,
        lifecycle_version: row.try_get("lifecycle_version")?,
        last_receipt: row.try_get("last_receipt")?,
        direct,
    }))
}

async fn exact(db: &mut SqliteConnection, job: &Job) -> Res<bool> {
    let Some(mut now) = observe(db, &job.evidence.completed.key.attempt_id, job.recovery).await?
    else {
        return Ok(false);
    };
    // A boot park may advance the lifecycle version. All other pins must match.
    if job.recovery {
        now.lifecycle_version = job.evidence.lifecycle_version;
    }
    Ok(now == job.evidence)
}

pub(super) async fn seed(db: &mut SqliteConnection, build: &str) -> Res<()> {
    sqlx::query(
        "INSERT OR IGNORE INTO lifecycle_state(build_id,phase,round,version) VALUES(?,'build',1,1)",
    )
    .bind(build)
    .execute(db)
    .await?;
    Ok(())
}

pub(super) async fn claim(db: &mut SqliteConnection) -> Res<Option<Job>> {
    let recovery: Option<(String, String, String, String)> = sqlx::query_as(
        "SELECT operation_id,evidence,before_oid,candidate FROM wi_operations
         WHERE state='recovering' ORDER BY seq LIMIT 1",
    )
    .fetch_optional(&mut *db)
    .await?;
    if let Some((id, raw, before, candidate)) = recovery {
        let evidence = decode(&raw)?;
        sqlx::query(
            "UPDATE wi_operations SET state='applying' WHERE operation_id=? AND state='recovering'",
        )
        .bind(&id)
        .execute(db)
        .await?;
        return Ok(Some(Job {
            id,
            evidence,
            plan: Some(Plan { before, candidate }),
            expected: None,
            recovery: true,
        }));
    }
    // A journal with an unknown Git result fences later Project operations.
    let next: Option<(String, String, Option<String>)> = sqlx::query_as("SELECT w.attempt_id,w.build_id,w.expected_tip FROM wi_current w
           LEFT JOIN lifecycle_state s USING(build_id)
           JOIN lifecycle_completed_attempts c USING(attempt_id)
          WHERE w.winner IS NULL AND (s.phase IS NULL OR (s.phase='build' AND s.resume_required=0))
            AND (w.operation_id IS NULL OR w.expected_tip IS NOT NULL)
            AND NOT EXISTS (SELECT 1 FROM wi_operations q WHERE q.project_id=w.project_id
                AND (q.state IN ('checking','applying','recovering')
                    OR (q.state='needs_attention' AND q.candidate IS NOT NULL
                        AND q.attempt_id!=w.attempt_id AND NOT EXISTS (
                            SELECT 1 FROM lifecycle_integrations i WHERE i.attempt_id=q.attempt_id))))
          ORDER BY c.rowid LIMIT 1")
        .fetch_optional(&mut *db).await?;
    let Some((attempt, build, expected)) = next else {
        return Ok(None);
    };
    audit(db, &build).await?.ok_or(Error::Stale)?;
    seed(db, &build).await?;
    let mut evidence = observe(db, &attempt, false).await?.ok_or(Error::Stale)?;
    let mut stale = false;
    if expected.is_some() {
        let accepted: String = sqlx::query_scalar(
            "SELECT r.evidence FROM wi_retries r JOIN wi_current w ON w.operation_id=r.previous WHERE w.attempt_id=?",
        ).bind(&attempt).fetch_one(&mut *db).await?;
        let frozen: Evidence = decode(&accepted)?;
        if frozen != evidence {
            stale = true;
            evidence = frozen;
        }
    }
    let id = Uuid::new_v4().to_string();
    let raw = serde_json::to_string(&evidence).map_err(|_| Error::Storage)?;
    let key = &evidence.completed.key;
    sqlx::query(
        "INSERT INTO wi_operations(operation_id,build_id,slice_id,project_id,attempt_id,evidence,state)
         VALUES(?,?,?,?,?,?,'checking')",
    )
    .bind(&id).bind(build).bind(&key.slice_id).bind(&key.project_id).bind(attempt).bind(raw)
    .execute(&mut *db).await?;
    let job = Job {
        id,
        evidence,
        plan: None,
        expected,
        recovery: false,
    };
    if stale {
        mark(db, &job, "needs_attention", None, "stale_state").await?;
    }
    Ok((!stale).then_some(job))
}

async fn mark(
    db: &mut SqliteConnection,
    job: &Job,
    state: &str,
    before: Option<&str>,
    code: &str,
) -> Res<()> {
    let change = sqlx::query(
        "UPDATE wi_operations SET state=?1,before_oid=coalesce(before_oid,?2),error_code=?3
         WHERE operation_id=?4 AND state=?5",
    )
    .bind(state)
    .bind(before)
    .bind(code)
    .bind(&job.id)
    .bind(if job.plan.is_some() {
        "applying"
    } else {
        "checking"
    })
    .execute(db)
    .await?;
    if change.rows_affected() != 1 {
        return Err(Error::Stale);
    }
    Ok(())
}

pub(super) async fn block(db: &mut SqliteConnection, job: &Job, failure: git::Failure) -> Res<()> {
    if !exact(db, job).await? {
        mark(db, job, "needs_attention", None, "stale_state").await
    } else if let git::Failure::Conflict(before) = failure {
        mark(db, job, "conflict", Some(&before), "integration_conflict").await?;
        leader::enqueue(
            db,
            &job.evidence.build,
            &job.evidence.completed.key.project_id,
            "integration_conflict",
            &job.id,
        )
        .await
    } else {
        mark(db, job, "needs_attention", None, "worktree_changed").await
    }
}

pub(super) async fn intent(db: &mut SqliteConnection, job: &Job) -> Res<bool> {
    let plan = job.plan.as_ref().ok_or(Error::Storage)?;
    let ok = exact(db, job).await?;
    if ok {
        let change = sqlx::query(
            "UPDATE wi_operations SET state='applying',before_oid=?,candidate=? WHERE operation_id=? AND state='checking'",
        ).bind(&plan.before).bind(&plan.candidate).bind(&job.id).execute(db).await?;
        if change.rows_affected() != 1 {
            return Err(Error::Stale);
        }
    } else {
        sqlx::query(
            "UPDATE wi_operations SET state='needs_attention',error_code='stale_state'
             WHERE operation_id=? AND state='checking'",
        )
        .bind(&job.id)
        .execute(db)
        .await?;
    }
    Ok(ok)
}

pub(super) async fn finish(db: &mut SqliteConnection, job: &Job, proven: bool) -> Res<()> {
    let plan = job.plan.as_ref().ok_or(Error::Storage)?;
    let key = &job.evidence.completed.key;
    if !exact(db, job).await? {
        return mark(db, job, "needs_attention", None, "stale_state").await;
    }
    if !proven {
        return mark(db, job, "needs_attention", None, "unproven_result").await;
    }
    let change = sqlx::query(
        "UPDATE wi_operations SET state='integrated'
         WHERE operation_id=? AND state='applying' AND before_oid=? AND candidate=? AND attempt_id=?",
    ).bind(&job.id).bind(&plan.before).bind(&plan.candidate).bind(&key.attempt_id)
        .execute(&mut *db).await?;
    if change.rows_affected() != 1 {
        return Err(Error::Stale);
    }
    let previous = if job.evidence.direct {
        let member = job.evidence.member().ok_or(Error::Stale)?;
        crate::builds::freeze::prepared_project_commit(db, &key.build_id, &member.id, &member.base)
            .await?
    } else {
        plan.before.clone()
    };
    let receipt = sqlx::query(
        "INSERT INTO lifecycle_integrations
         (build_id,slice_id,project_id,attempt_id,previous_mission_commit,mission_commit)
         VALUES(?,?,?,?,?,?)",
    )
    .bind(&key.build_id)
    .bind(&key.slice_id)
    .bind(&key.project_id)
    .bind(&key.attempt_id)
    .bind(previous)
    .bind(&plan.candidate)
    .execute(db)
    .await?;
    if receipt.rows_affected() != 1 {
        return Err(Error::Stale);
    }
    Ok(())
}

#[derive(Serialize)]
pub(super) struct Entry {
    attempt: AttemptKey,
    state: &'static str,
    receipt: Option<IntegrationReceipt>,
    error_code: Option<String>,
}

pub(super) async fn snapshot(database: &std::path::Path, mission: &str) -> Res<Vec<Entry>> {
    let mut db = crate::db::connect_sqlite(database, crate::db::Policy::Observation).await?;
    let mut tx = db.begin().await?;
    if !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM mission_approvals WHERE mission_id=?)",
    )
    .bind(mission)
    .fetch_one(&mut *tx)
    .await?
    {
        return Err(Error::MissingMission);
    }
    let rows = sqlx::query(
        "SELECT build_id,slice_id,attempt_id,project_id,winner,previous_mission_commit,mission_commit,
                status,expected_tip,failure
         FROM wi_current WHERE mission_id=? ORDER BY slice_id",
    ).bind(mission).fetch_all(&mut *tx).await?;
    tx.commit().await?;
    let mut entries = Vec::new();
    for row in rows {
        let attempt = AttemptKey {
            build_id: row.try_get("build_id")?,
            slice_id: row.try_get("slice_id")?,
            attempt_id: row.try_get("attempt_id")?,
            project_id: row.try_get("project_id")?,
        };
        let winner = row.try_get::<Option<String>, _>("winner")?;
        let receipt = if winner.as_ref() == Some(&attempt.attempt_id) {
            Some(IntegrationReceipt {
                key: attempt.clone(),
                previous_mission_commit: row.try_get("previous_mission_commit")?,
                mission_commit: row.try_get("mission_commit")?,
            })
        } else {
            None
        };
        let status = row.try_get::<Option<String>, _>("status")?;
        let state = if receipt.is_some() {
            "integrated"
        } else if winner.is_some() {
            "needs_attention"
        } else if row.try_get::<Option<String>, _>("expected_tip")?.is_some() {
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
                row.try_get::<Option<String>, _>("failure")?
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

pub(super) async fn retry(
    db: &mut SqliteConnection,
    mission: &str,
    attempt: &str,
    request: &str,
) -> Res<Option<Retry>> {
    let mission_exists = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM mission_approvals WHERE mission_id=?)",
    )
    .bind(mission)
    .fetch_one(&mut *db)
    .await?;
    if !mission_exists {
        return Err(Error::MissingMission);
    }
    let saved: Option<String> = sqlx::query_scalar(
        "SELECT o.attempt_id FROM wi_retries r JOIN wi_operations o ON o.operation_id=r.previous
         WHERE r.mission_id=? AND r.request_id=?",
    )
    .bind(mission)
    .bind(request)
    .fetch_optional(&mut *db)
    .await?;
    if let Some(saved) = saved {
        return if saved == attempt {
            Ok(None)
        } else {
            Err(Error::Conflict)
        };
    }
    let owned = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM lifecycle_worker_attempts a JOIN build_authorizations b USING(build_id)
                       WHERE a.attempt_id=? AND b.mission_id=?)",
    ).bind(attempt).bind(mission).fetch_one(&mut *db).await?;
    if !owned {
        return Err(Error::MissingAttempt);
    }
    let evidence = observe(db, attempt, false).await?.ok_or(Error::Stale)?;
    let (previous, before, uncertain, raw): (String, Option<String>, bool, String) = sqlx::query_as(
        "SELECT q.operation_id,q.before_oid,q.candidate IS NOT NULL,q.evidence FROM wi_current w
         JOIN wi_operations q USING(operation_id)
         WHERE w.attempt_id=? AND w.expected_tip IS NULL AND q.state IN ('conflict','needs_attention')",
    ).bind(attempt).fetch_optional(db).await?.ok_or(Error::Stale)?;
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

pub(super) async fn accept(
    db: &mut SqliteConnection,
    check: &Retry,
    request: &str,
    tip: &str,
) -> Res<bool> {
    let mission = &check.evidence.build.key.mission_id;
    let attempt = &check.evidence.completed.key.attempt_id;
    let Some(now) = retry(db, mission, attempt, request).await? else {
        return Ok(false);
    };
    if now != *check {
        return Err(Error::Stale);
    }
    let raw = serde_json::to_string(&check.evidence).map_err(|_| Error::Storage)?;
    sqlx::query("INSERT INTO wi_retries VALUES(?,?,?,?,?)")
        .bind(mission)
        .bind(request)
        .bind(&check.previous)
        .bind(tip)
        .bind(raw)
        .execute(db)
        .await?;
    Ok(true)
}

// The transaction ends before returning authority to the Git caller.
pub(super) async fn authorized(db: &mut SqliteConnection, job: &Job) -> Res<bool> {
    let plan = job.plan.as_ref().ok_or(Error::Storage)?;
    let owner = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM wi_operations WHERE operation_id=? AND state='applying'
         AND attempt_id=? AND before_oid=? AND candidate=?)",
    )
    .bind(&job.id)
    .bind(&job.evidence.completed.key.attempt_id)
    .bind(&plan.before)
    .bind(&plan.candidate)
    .fetch_one(&mut *db)
    .await?;
    Ok(owner && exact(db, job).await?)
}
