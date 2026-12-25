//! SQLite is the only dispatch authority. No transaction spans Git or Leader I/O.
use std::{collections::BTreeMap, path::Path};

use reylo::sqlx::{self, Connection as _, SqliteConnection};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{
    Acceptance, Authority, Conflict, DB, Error, Job, Member, Res, ReviewInput, ReviewVerdict,
    STALE, Service, id,
};
use crate::db;
use crate::{builds::git, lifecycle_contract::BuildKey};

#[cfg(test)]
pub(crate) const SCHEMA: &str = include_str!("../../../tests/fixtures/schema/merge.sql");

pub(super) async fn park(root: &Path) -> reylo::sqlx::Result<()> {
    let mut db = db::connect_sqlite(&root.join("host.sqlite3"), db::Policy::Merge).await?;
    reylo::sqlx::query(
        "UPDATE mission_merge_operations SET state='recovering'
         WHERE state IN ('queued','running')",
    )
    .execute(&mut db)
    .await?;
    Ok(())
}

impl Service {
    pub(super) async fn write<T: Send + 'static>(
        &self,
        action: impl for<'a> FnOnce(
            &'a mut SqliteConnection,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Res<T>> + Send + 'a>,
        > + Send
        + 'static,
    ) -> Res<T> {
        let file = self.root.join("host.sqlite3");
        tokio::spawn(async move {
            db::write_sqlite_with(&file, db::Policy::Merge, async |db| action(db).await).await
        })
        .await
        .map_err(|_| DB)?
    }

    pub(super) async fn checked<T: Send + 'static>(
        &self,
        job: &Job,
        action: impl for<'a> FnOnce(
            &'a mut SqliteConnection,
            &'a Job,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Res<T>> + Send + 'a>,
        > + Send
        + 'static,
    ) -> Res<T> {
        let job = job.clone();
        self.write(move |db| {
            Box::pin(async move {
                guard(db, &job).await?;
                action(db, &job).await
            })
        })
        .await
    }
}

fn encode(v: &impl Serialize) -> Res<String> {
    serde_json::to_string(v).map_err(|_| DB)
}

fn decode<T: DeserializeOwned>(s: &str) -> Res<T> {
    serde_json::from_str(s).map_err(|_| DB)
}

fn one(n: u64) -> Res<()> {
    if n == 1 { Ok(()) } else { Err(STALE) }
}

const AUTHORITY_SQL: &str = "SELECT b.build_id,b.revision,s.round,s.version,r.input_json,r.verdict_json,a.selection_json
           FROM mission_approvals a JOIN mission_delivery_gate g USING(mission_id)
           JOIN build_authorizations b ON b.mission_id=a.mission_id AND b.build_id=g.build_id
           JOIN lifecycle_state s ON s.build_id=b.build_id
           JOIN lifecycle_reviews r ON r.build_id=s.build_id AND r.round=s.round AND r.review_id=s.review_id
          WHERE a.mission_id=?1 AND r.review_id=?2 AND b.revision=g.approved_revision
            AND b.revision=g.spec_revision AND b.state='ready' AND s.phase='in_review'
            AND s.resume_required=0 AND s.blocker IS ?3 AND r.verdict_json IS NOT NULL";
const COUNTS_SQL: &str = "SELECT (SELECT count(*) FROM mission_members WHERE mission_id=?),
                (SELECT count(*) FROM build_members WHERE build_id=?)";
const MEMBERS_SQL: &str =
    "SELECT m.project_id,m.location,m.base_commit,m.branch,m.path,m.directory_id,
                m.base_branch
           FROM build_members m JOIN mission_members mm ON mm.project_id=m.project_id
          WHERE mm.mission_id=? AND m.build_id=? AND m.state='ready' ORDER BY m.project_id";

fn validate_review(
    key: &BuildKey,
    review: &str,
    round: u32,
    input: &str,
    verdict: &str,
) -> Res<(ReviewInput, ReviewVerdict)> {
    let input: ReviewInput = decode(input)?;
    let verdict: ReviewVerdict = decode(verdict)?;
    if &input.build != key
        || input.review_id != review
        || input.round != round
        || id(&key.build_id).ok().as_ref() != Some(&key.build_id)
        || !(1..=8).contains(&input.projects.len())
        || !matches!(&verdict, ReviewVerdict::Passed { summary } if !summary.trim().is_empty())
    {
        return Err(STALE);
    }
    Ok((input, verdict))
}

fn validate_member(
    mission: &str,
    project: &crate::lifecycle_contract::ReviewedProject,
    member: &Member,
    base_branch: &str,
    prior: &[Member],
) -> Res<()> {
    if member.project != project.project_id
        || id(&member.project).ok().as_ref() != Some(&member.project)
        || member.branch != format!("sakti/m/{mission}/{}", member.project)
        || !git::branch(&project.target_branch)
        || project.target_branch != base_branch
        || project.target_branch.starts_with("refs/heads/sakti/")
        || !git::oid(&member.base)
        || !git::oid(&project.mission_commit)
        || !git::oid(&project.target_commit)
        || project
            .merge_candidate
            .as_deref()
            .is_some_and(|candidate| !git::oid(candidate) || candidate == project.mission_commit)
        || prior
            .iter()
            .any(|item| item.location.common == member.location.common)
    {
        return Err(STALE);
    }
    Ok(())
}

type AuthorityRow = (String, u32, u32, i64, String, String, String);
type MemberRow = (String, String, String, String, String, String, String);

async fn authority_sqlx(
    db: &mut SqliteConnection,
    mission: &str,
    review: &str,
    active: bool,
) -> Res<(Authority, i64)> {
    let (build_id, spec_revision, round, version, raw_input, raw_verdict, leader): AuthorityRow =
        sqlx::query_as(AUTHORITY_SQL)
            .bind(mission)
            .bind(review)
            .bind(active.then_some("merge_active"))
            .fetch_optional(&mut *db)
            .await?
            .ok_or(STALE)?;
    let key = BuildKey {
        mission_id: mission.into(),
        build_id,
        spec_revision,
    };
    let (input, verdict) = validate_review(&key, review, round, &raw_input, &raw_verdict)?;
    let counts: (i64, i64) = sqlx::query_as(COUNTS_SQL)
        .bind(mission)
        .bind(&key.build_id)
        .fetch_one(&mut *db)
        .await?;
    let count = input.projects.len() as i64;
    if counts != (count, count) {
        return Err(STALE);
    }
    let rows: Vec<MemberRow> = sqlx::query_as(MEMBERS_SQL)
        .bind(mission)
        .bind(&key.build_id)
        .fetch_all(db)
        .await?;
    if rows.len() != input.projects.len() {
        return Err(STALE);
    }
    let mut members = Vec::new();
    for (project, (id, location, base, branch, path, directory, base_branch)) in
        input.projects.iter().zip(rows)
    {
        let member = Member {
            project: id,
            location: decode(&location)?,
            base,
            branch,
            tree: path.into(),
            directory,
        };
        validate_member(mission, project, &member, &base_branch, &members)?;
        members.push(member);
    }
    Ok((
        Authority {
            input,
            verdict,
            members,
            leader: decode(&leader)?,
        },
        version,
    ))
}

pub(super) type Receipts = BTreeMap<String, String>;

const RECEIPTS: &str =
    "SELECT project_id,review_id,target_branch,reviewed_mission_commit,merged_commit
       FROM lifecycle_merged_projects WHERE build_id=?";
type ReceiptRow = (String, String, String, String, String);

pub(super) async fn receipts_sqlx(
    db: &mut SqliteConnection,
    authority: &Authority,
) -> Res<Receipts> {
    let rows = sqlx::query_as(RECEIPTS)
        .bind(&authority.input.build.build_id)
        .fetch_all(db)
        .await?;
    validate_receipts(authority, rows)
}

fn validate_receipts(a: &Authority, rows: Vec<ReceiptRow>) -> Res<Receipts> {
    let mut result = BTreeMap::new();
    for (pid, original, target, reviewed, oid) in rows {
        let p = a
            .input
            .projects
            .iter()
            .find(|p| p.project_id == pid)
            .ok_or(STALE)?;
        if p.target_branch != target
            || p.mission_commit != reviewed
            || !git::oid(&oid)
            || (original != a.input.review_id && p.merged_commit.as_ref() != Some(&oid))
            || (original == a.input.review_id && p.merged_commit.is_some())
        {
            return Err(STALE);
        }
        result.insert(pid, oid);
    }
    for p in &a.input.projects {
        if p.merged_commit.is_some() && result.get(&p.project_id) != p.merged_commit.as_ref() {
            return Err(STALE);
        }
    }
    Ok(result)
}

async fn conflict(db: &mut SqliteConnection, review: &str) -> Res<Option<(String, Conflict)>> {
    let raw: Option<(String, String)> = sqlx::query_as(
        "SELECT s.project_id,s.evidence_json FROM mission_merge_steps s
           JOIN mission_merge_operations o USING(operation_id)
          WHERE o.review_id=?1 AND s.state='conflict'
            AND NOT EXISTS (SELECT 1 FROM mission_merge_steps t
                JOIN mission_merge_operations n USING(operation_id)
                WHERE n.review_id=?1 AND t.project_id=s.project_id
                  AND t.seq>s.seq AND t.state IN ('accepted','merged'))
          ORDER BY s.seq DESC LIMIT 1",
    )
    .bind(review)
    .fetch_optional(db)
    .await?;
    raw.map(|(project, body)| Ok((project, decode(&body)?)))
        .transpose()
}

async fn mission_sqlx(db: &mut SqliteConnection, mission: &str) -> Res<()> {
    sqlx::query_scalar::<_, i64>("SELECT 1 FROM mission_approvals WHERE mission_id=?")
        .bind(mission)
        .fetch_optional(db)
        .await?
        .ok_or(Error("mission_not_found"))?;
    Ok(())
}

pub(super) async fn authorize(
    db: &mut SqliteConnection,
    mission: &str,
    request: &str,
    review: &str,
    repair: Option<&str>,
) -> Res<bool> {
    mission_sqlx(db, mission).await?;
    let prior: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT review_id,repair_project FROM mission_merge_operations WHERE mission_id=? AND request_id=?",
    ).bind(mission).bind(request).fetch_optional(&mut *db).await?;
    if let Some((prior, project)) = prior {
        return if prior == review && project.as_deref() == repair {
            Ok(false)
        } else {
            Err(Error("idempotency_conflict"))
        };
    }
    sqlx::query_scalar::<_, i64>(
        "SELECT 1 FROM lifecycle_reviews r JOIN build_authorizations b USING(build_id)
         WHERE b.mission_id=? AND r.review_id=?",
    )
    .bind(mission)
    .bind(review)
    .fetch_optional(&mut *db)
    .await?
    .ok_or(Error("review_not_found"))?;
    if let Some(project) = repair {
        sqlx::query_scalar::<_, i64>(
            "SELECT 1 FROM mission_members WHERE mission_id=? AND project_id=?",
        )
        .bind(mission)
        .bind(project)
        .fetch_optional(&mut *db)
        .await?
        .ok_or(Error("project_not_found"))?;
    }
    let (authority, version) = authority_sqlx(db, mission, review, false).await?;
    let input = &authority.input;
    let uncertain = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM mission_merge_steps s JOIN mission_merge_operations o
         USING(operation_id) WHERE o.build_id=? AND s.state='uncertain')",
    )
    .bind(&input.build.build_id)
    .fetch_one(&mut *db)
    .await?;
    if uncertain {
        return Err(STALE);
    }
    let receipts = receipts_sqlx(db, &authority).await?;
    let pending = conflict(db, review).await?;
    if pending.as_ref().map(|(id, _)| id.as_str()) != repair
        || repair.is_some_and(|project| receipts.contains_key(project))
    {
        return Err(STALE);
    }
    let next = version.checked_add(1).ok_or(STALE)?;
    let locked = sqlx::query(
        "UPDATE lifecycle_state SET version=version+1,blocker='merge_active'
         WHERE build_id=? AND phase='in_review' AND round=? AND version=? AND review_id=?
           AND resume_required=0 AND blocker IS NULL",
    )
    .bind(&input.build.build_id)
    .bind(input.round)
    .bind(version)
    .bind(review)
    .execute(&mut *db)
    .await?;
    if locked.rows_affected() != 1 {
        return Err(STALE);
    }
    let op = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO mission_merge_operations(operation_id,mission_id,request_id,build_id,
         review_id,repair_project,authority,claimed_version,state) VALUES(?,?,?,?,?,?,?,?,'queued')",
    ).bind(&op).bind(mission).bind(request).bind(&input.build.build_id).bind(review)
      .bind(repair).bind(encode(&authority)?).bind(next).execute(&mut *db).await?;
    if let Some((project, evidence)) = pending {
        sqlx::query(
            "INSERT INTO mission_merge_steps(operation_id,project_id,state,evidence_json)
                     VALUES(?,?,'repairing',?)",
        )
        .bind(op)
        .bind(project)
        .bind(encode(&evidence)?)
        .execute(db)
        .await?;
    }
    Ok(true)
}

/// A Host can be interrupted during its startup audit or observe a concurrently
/// revoked gate. Quarantine the old operation, never weaken a new owner's CAS.
/// Do not let one such journal take down the pump for unrelated Missions.
pub(super) async fn quarantine(db: &mut SqliteConnection, job: &Job) -> Res<()> {
    let input = &job.scope.input;
    let changed = sqlx::query(
        "UPDATE lifecycle_state SET blocker='merge_uncertain',version=version+1
         WHERE build_id=? AND phase='in_review' AND round=? AND review_id=? AND version=?
           AND blocker='merge_active'",
    )
    .bind(&input.build.build_id)
    .bind(input.round)
    .bind(&input.review_id)
    .bind(job.version)
    .execute(&mut *db)
    .await?;
    sqlx::query(
        "UPDATE mission_merge_steps SET state='uncertain',error_code='authority_changed'
         WHERE operation_id=? AND state IN ('merging','repairing')",
    )
    .bind(&job.id)
    .execute(&mut *db)
    .await?;
    let reason = if changed.rows_affected() == 1 {
        "authority_changed"
    } else {
        "ownership_lost"
    };
    let operation = sqlx::query(
        "UPDATE mission_merge_operations SET state='needs_attention',reason=?
         WHERE operation_id=? AND state IN ('running','recovering')",
    )
    .bind(reason)
    .bind(&job.id)
    .execute(db)
    .await?;
    if operation.rows_affected() != 1 {
        return Err(STALE);
    }
    Ok(())
}

type JobRow = (String, String, i64, Option<String>, String);

pub(super) async fn claim(db: &mut SqliteConnection) -> Res<Option<Job>> {
    let row: Option<JobRow> = sqlx::query_as(
        "SELECT operation_id,authority,claimed_version,repair_project,state
         FROM mission_merge_operations WHERE state IN ('recovering','queued')
         ORDER BY state='recovering' DESC,seq LIMIT 1",
    )
    .fetch_optional(&mut *db)
    .await?;
    let Some((id, scope, version, repair, state)) = row else {
        return Ok(None);
    };
    let job = Job {
        id,
        scope: decode(&scope)?,
        version,
        repair,
        recovering: state == "recovering",
    };
    if !job.recovering {
        let change = sqlx::query(
            "UPDATE mission_merge_operations SET state='running' WHERE operation_id=? AND state='queued'",
        ).bind(&job.id).execute(db).await?;
        if change.rows_affected() != 1 {
            return Err(STALE);
        }
    }
    Ok(Some(job))
}

async fn guard(db: &mut SqliteConnection, job: &Job) -> Res<()> {
    let i = &job.scope.input;
    let (a, v) = authority_sqlx(db, &i.build.mission_id, &i.review_id, true).await?;
    if a != job.scope || v != job.version {
        return Err(STALE);
    }
    sqlx::query_scalar::<_, i64>(
        "SELECT 1 FROM mission_merge_operations WHERE operation_id=?
         AND state IN ('running','recovering') AND claimed_version=?",
    )
    .bind(&job.id)
    .bind(v)
    .fetch_optional(db)
    .await?
    .ok_or(STALE)?;
    Ok(())
}

pub(super) async fn accepted(
    db: &mut SqliteConnection,
    job: &Job,
    pid: &str,
) -> Res<Option<Acceptance>> {
    let raw: Option<String> = sqlx::query_scalar(
        "SELECT s.evidence_json FROM mission_merge_steps s JOIN mission_merge_operations o USING(operation_id)
         WHERE o.review_id=? AND s.project_id=? AND s.state='accepted' ORDER BY s.seq DESC LIMIT 1",
    ).bind(&job.scope.input.review_id).bind(pid).fetch_optional(db).await?;
    raw.as_deref().map(decode).transpose()
}

pub(super) async fn repair_evidence(db: &mut SqliteConnection, job: &Job) -> Res<Conflict> {
    let raw: String = sqlx::query_scalar(
        "SELECT evidence_json FROM mission_merge_steps WHERE operation_id=? AND state='repairing'",
    )
    .bind(&job.id)
    .fetch_one(db)
    .await?;
    decode(&raw)
}

pub(super) async fn reject(
    db: &mut SqliteConnection,
    job: &Job,
    index: usize,
    proof: &Acceptance,
) -> Res<()> {
    one(sqlx::query(
        "UPDATE mission_merge_steps SET candidate=?,evidence_json=?
          WHERE operation_id=? AND state='repairing'",
    )
    .bind(&proof.candidate)
    .bind(encode(proof)?)
    .bind(&job.id)
    .execute(&mut *db)
    .await?
    .rows_affected())?;
    failure(
        db,
        job,
        index,
        "requires_review",
        None,
        End::Stale("unproven_repair".into()),
    )
    .await
}

pub(super) async fn accept(db: &mut SqliteConnection, job: &Job, proof: &Acceptance) -> Res<()> {
    one(sqlx::query(
        "UPDATE mission_merge_steps SET state='accepted',candidate=?,evidence_json=?
         WHERE operation_id=? AND state='repairing'",
    )
    .bind(&proof.candidate)
    .bind(encode(proof)?)
    .bind(&job.id)
    .execute(&mut *db)
    .await?
    .rows_affected())?;
    finish(db, job, End::Await).await
}

#[derive(Clone)]
pub(super) struct Intent {
    pub index: usize,
    pub candidate: String,
    pub checked_out: bool,
}

pub(super) async fn intent(db: &mut SqliteConnection, job: &Job, effect: &Intent) -> Res<()> {
    let p = &job.scope.input.projects[effect.index];
    if receipts_sqlx(db, &job.scope)
        .await?
        .contains_key(&p.project_id)
    {
        return Err(STALE);
    }
    sqlx::query(
        "INSERT INTO mission_merge_steps(operation_id,project_id,state,candidate,checkout_json)
         VALUES(?,?,'merging',?,?)",
    )
    .bind(&job.id)
    .bind(&p.project_id)
    .bind(&effect.candidate)
    .bind(encode(&effect.checked_out)?)
    .execute(&mut *db)
    .await?;
    Ok(())
}

pub(super) async fn outstanding(db: &mut SqliteConnection, job: &Job) -> Res<Option<Intent>> {
    let row: Option<(String, String, String)> = sqlx::query_as(
        "SELECT project_id,candidate,checkout_json FROM mission_merge_steps
         WHERE operation_id=? AND state='merging'",
    )
    .bind(&job.id)
    .fetch_optional(db)
    .await?;
    let Some((pid, candidate, checkout)) = row else {
        return Ok(None);
    };
    let index = job
        .scope
        .members
        .iter()
        .position(|m| m.project == pid)
        .ok_or(DB)?;
    Ok(Some(Intent {
        index,
        candidate,
        checked_out: decode(&checkout)?,
    }))
}

pub(super) async fn confirm(db: &mut SqliteConnection, job: &Job, effect: &Intent) -> Res<()> {
    let input = &job.scope.input;
    let p = &input.projects[effect.index];
    one(sqlx::query(
        "UPDATE mission_merge_steps SET state='merged'
          WHERE operation_id=? AND project_id=? AND state='merging' AND candidate=?",
    )
    .bind(&job.id)
    .bind(&p.project_id)
    .bind(&effect.candidate)
    .execute(&mut *db)
    .await?
    .rows_affected())?;
    sqlx::query(
        "INSERT INTO lifecycle_merged_projects(build_id,project_id,review_id,
         target_branch,reviewed_mission_commit,merged_commit) VALUES(?,?,?,?,?,?)",
    )
    .bind(&input.build.build_id)
    .bind(&p.project_id)
    .bind(&input.review_id)
    .bind(&p.target_branch)
    .bind(&p.mission_commit)
    .bind(&effect.candidate)
    .execute(&mut *db)
    .await?;
    Ok(())
}

pub(super) enum End {
    Await,
    Done,
    Stale(String),
    Attention(String),
    Uncertain,
}

pub(super) async fn failure(
    db: &mut SqliteConnection,
    job: &Job,
    index: usize,
    code: &str,
    conflict: Option<&Conflict>,
    end: End,
) -> Res<()> {
    let state = match (&end, conflict) {
        (End::Uncertain, _) => "uncertain",
        (_, Some(_)) => "conflict",
        (End::Await, _) => "aborted",
        _ => "failed",
    };
    let pid = &job.scope.members[index].project;
    // An unrelated Project can drift after intent and before the first Git operation.
    sqlx::query(
        "UPDATE mission_merge_steps SET state='aborted',error_code='approval_cancelled'
          WHERE operation_id=? AND project_id!=? AND state IN ('merging','repairing')",
    )
    .bind(&job.id)
    .bind(pid)
    .execute(&mut *db)
    .await?;
    if sqlx::query(
        "UPDATE mission_merge_steps SET state=?,error_code=?
          WHERE operation_id=? AND project_id=? AND state IN ('merging','repairing')",
    )
    .bind(state)
    .bind(code)
    .bind(&job.id)
    .bind(pid)
    .execute(&mut *db)
    .await?
    .rows_affected()
        == 0
    {
        sqlx::query(
            "INSERT INTO mission_merge_steps(operation_id,project_id,state,error_code,evidence_json)
             VALUES(?,?,?,?,?) ON CONFLICT(operation_id,project_id) DO NOTHING",
        )
        .bind(&job.id)
        .bind(pid)
        .bind(state)
        .bind(code)
        .bind(conflict.map(encode).transpose()?)
        .execute(&mut *db)
        .await?;
    }
    finish(db, job, end).await
}

pub(super) async fn finish(db: &mut SqliteConnection, job: &Job, end: End) -> Res<()> {
    let input = &job.scope.input;
    let (state, phase, reason, blocker) = match &end {
        End::Await => ("awaiting_approval", "in_review", None, None),
        End::Done => {
            if receipts_sqlx(db, &job.scope).await?.len() != input.projects.len()
                || conflict(db, &input.review_id).await?.is_some()
                || outstanding(db, job).await?.is_some()
            {
                return Err(STALE);
            }
            ("done", "done", None, None)
        }
        End::Stale(reason) => ("needs_attention", "build", Some(reason.as_str()), None),
        End::Attention(reason) => ("needs_attention", "in_review", Some(reason.as_str()), None),
        End::Uncertain => (
            "needs_attention",
            "in_review",
            Some("merge_uncertain"),
            Some("merge_uncertain"),
        ),
    };
    one(sqlx::query(
        "UPDATE lifecycle_state SET phase=?,version=version+1,blocker=?,review_id=?
          WHERE build_id=? AND phase='in_review' AND round=? AND version=? AND review_id=?
            AND blocker='merge_active' AND resume_required=0",
    )
    .bind(phase)
    .bind(blocker)
    .bind((phase != "build").then_some(&input.review_id))
    .bind(&input.build.build_id)
    .bind(input.round)
    .bind(job.version)
    .bind(&input.review_id)
    .execute(&mut *db)
    .await?
    .rows_affected())?;
    one(sqlx::query(
        "UPDATE mission_merge_operations SET state=?,reason=?
          WHERE operation_id=? AND state IN ('running','recovering')",
    )
    .bind(state)
    .bind(reason)
    .bind(&job.id)
    .execute(&mut *db)
    .await?
    .rows_affected())
}

pub(super) async fn snapshot(root: &Path, mid: &str) -> Res<Value> {
    let mut db = db::connect_sqlite(&root.join("host.sqlite3"), db::Policy::Observation).await?;
    let mut tx = db.begin().await?;
    let result = snapshot_in(&mut tx, mid).await?;
    tx.commit().await?;
    Ok(result)
}

async fn snapshot_in(db: &mut SqliteConnection, mid: &str) -> Res<Value> {
    mission_sqlx(db, mid).await?;
    let row: Option<(String, Option<String>, String)> = sqlx::query_as(
        "SELECT s.phase,s.review_id,s.build_id FROM mission_delivery_gate g
         JOIN lifecycle_state s USING(build_id) WHERE g.mission_id=?",
    )
    .bind(mid)
    .fetch_optional(&mut *db)
    .await?;
    let empty = || json!({"state":"waiting","review_id":null,"operation_id":null,"projects":[]});
    let Some((phase, current, bid)) = row else {
        return Ok(empty());
    };
    let op: Option<(String, String, String)> = sqlx::query_as(
        "SELECT operation_id,state,review_id FROM mission_merge_operations
          WHERE build_id=?1 AND (?2 IS NULL OR review_id=?2) ORDER BY seq DESC LIMIT 1",
    )
    .bind(&bid)
    .bind(&current)
    .fetch_optional(&mut *db)
    .await?;
    let Some(rid) = current.as_ref().or_else(|| op.as_ref().map(|row| &row.2)) else {
        return Ok(empty());
    };
    let raw: String = sqlx::query_scalar(
        "SELECT input_json FROM lifecycle_reviews WHERE review_id=? AND build_id=?",
    )
    .bind(rid)
    .bind(&bid)
    .fetch_one(&mut *db)
    .await?;
    let input: ReviewInput = decode(&raw)?;
    let state = match (phase.as_str(), op.as_ref().map(|o| o.1.as_str())) {
        ("done", _) => "done",
        ("in_review", None) => "awaiting_approval",
        ("in_review", Some("recovering")) => "running",
        ("in_review", Some(s)) => s,
        _ => "waiting",
    };
    let mut projects = Vec::new();
    for p in input.projects {
        let merged: Option<String> = sqlx::query_scalar(
            "SELECT merged_commit FROM lifecycle_merged_projects WHERE build_id=? AND project_id=?",
        )
        .bind(&bid)
        .bind(&p.project_id)
        .fetch_optional(&mut *db)
        .await?;
        let step: Option<(String, Option<String>)> = sqlx::query_as("SELECT s.state,s.error_code FROM mission_merge_steps s JOIN mission_merge_operations o USING(operation_id)
              WHERE o.review_id=? AND s.project_id=? ORDER BY s.seq DESC LIMIT 1")
            .bind(rid).bind(&p.project_id).fetch_optional(&mut *db).await?;
        let (status, error) = match step {
            _ if merged.is_some() => ("merged", None),
            Some((s, _)) if matches!(s.as_str(), "merging" | "repairing") => ("merging", None),
            Some((s, error)) if s == "conflict" => ("conflict", error),
            Some((s, error)) if s == "failed" || s == "uncertain" => ("needs_attention", error),
            _ => ("pending", None),
        };
        projects.push(json!({"project_id":p.project_id,"state":status,
            "merged_commit":merged,"error_code":error}));
    }
    let mut body = json!({"review_id":current,"operation_id":op.as_ref().map(|row| &row.0),"state":state,
        "projects":projects});
    if let Some((id, _, _)) = &op
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='assessment_advisories')",
        ).fetch_one(&mut *db).await?
    {
        let history = sqlx::query_as::<_, (String, Option<String>, String, String)>(
            "SELECT a.id,a.previous,a.state,a.partial FROM assessment_attempts a
             JOIN assessment_sessions s ON s.id=a.session WHERE s.parent=? AND s.kind='merge' ORDER BY a.rowid",
        ).bind(id).fetch_all(&mut *db).await?;
        if !history.is_empty() {
            body["assessment_attempts"] = json!(history.into_iter()
                .map(|(attempt, previous, state, text)| json!({"attempt_id":attempt,"previous_attempt_id":previous,"state":state,"text":text}))
                .collect::<Vec<_>>());
        }
        if assessment_current_sqlx(db, id, true).await?
            && let Some(raw) = sqlx::query_scalar::<_, String>(
                "SELECT result FROM assessment_advisories WHERE parent=?",
            ).bind(id).fetch_optional(db).await?
        {
            body["assessment_advice"] = decode::<Value>(&raw)?;
        }
    }
    Ok(body)
}

const ASSESSMENT_INPUT: &str = "SELECT o.mission_id,o.review_id,o.authority,o.claimed_version,o.repair_project,s.evidence_json
        FROM mission_merge_operations o JOIN mission_merge_steps s ON s.operation_id=o.operation_id AND s.project_id=o.repair_project
        WHERE o.operation_id=?1 AND ((?2=0 AND o.state='running' AND s.state='repairing')
            OR (?2=1 AND o.state='awaiting_approval' AND s.state='aborted' AND s.error_code='assessment_parked'))
        AND NOT EXISTS(SELECT 1 FROM mission_merge_operations newer WHERE newer.build_id=o.build_id AND newer.seq>o.seq)";

async fn assessment_current_sqlx(db: &mut SqliteConnection, op: &str, parked: bool) -> Res<bool> {
    let row = sqlx::query_as::<_, (String, String, String, i64, String, String)>(ASSESSMENT_INPUT)
        .bind(op)
        .bind(parked)
        .fetch_optional(&mut *db)
        .await?;
    let Some((mission, review, raw, claimed, project, evidence)) = row else {
        return Ok(false);
    };
    let (current, version) = match authority_sqlx(db, &mission, &review, !parked).await {
        Ok(value) => value,
        Err(error) if error.0 == STALE.0 => return Ok(false),
        Err(error) => return Err(error),
    };
    let saved: Authority = decode(&raw)?;
    if saved != current || Some(version) != claimed.checked_add(i64::from(parked)) {
        return Ok(false);
    }
    let _: Conflict = decode(&evidence)?;
    let receipts = match receipts_sqlx(db, &current).await {
        Ok(value) => value,
        Err(error) if error.0 == STALE.0 => return Ok(false),
        Err(error) => return Err(error),
    };
    Ok(!receipts.contains_key(&project))
}

/// Rebuild the exact advisory input without taking merge authority. A resumed assessment
/// accepts only the parked operation's immediate successor version, never a later approval.
pub(crate) async fn assessment_input_sqlx(
    db: &mut SqliteConnection,
    op: &str,
    parked: bool,
) -> sqlx::Result<Option<(super::RepairRequest, String)>> {
    let row = sqlx::query_as::<_, (String, String, String, i64, String, String)>(ASSESSMENT_INPUT)
        .bind(op)
        .bind(parked)
        .fetch_optional(&mut *db)
        .await?;
    let Some((mid, review, raw, claimed, project, evidence)) = row else {
        return Ok(None);
    };
    let (current, version) = match authority_sqlx(db, &mid, &review, !parked).await {
        Ok(a) => a,
        Err(e) if e.0 == DB.0 => return Err(sqlx::Error::Protocol("store_unavailable".into())),
        Err(_) => return Ok(None),
    };
    let saved: Authority = serde_json::from_str(&raw)
        .map_err(|_| sqlx::Error::Protocol("invalid_authority".into()))?;
    if current != saved || Some(version) != claimed.checked_add(i64::from(parked)) {
        return Ok(None);
    }
    let evidence: super::Conflict = serde_json::from_str(&evidence)
        .map_err(|_| sqlx::Error::Protocol("invalid_evidence".into()))?;
    let receipts = match receipts_sqlx(db, &current).await {
        Ok(r) => r,
        Err(e) if e.0 == DB.0 => return Err(sqlx::Error::Protocol("store_unavailable".into())),
        Err(_) => return Ok(None),
    };
    if receipts.contains_key(&project) {
        return Ok(None);
    }
    let authority = serde_json::to_string(&(claimed, raw, receipts))
        .map_err(|_| sqlx::Error::Protocol("invalid_authority".into()))?;
    Ok(Some((
        super::RepairRequest {
            operation_id: op.to_owned(),
            input: current.input,
            project_id: project,
            evidence,
            leader: current.leader,
        },
        authority,
    )))
}

/// The assessment sees only frozen evidence. Check the underlying pins separately without
/// retaining any SQLite lock and without constructing a merge candidate or writing a ref.
pub(crate) async fn assessment_pins(
    root: std::path::PathBuf,
    op: String,
    parked: bool,
    stop: super::Stop,
) -> bool {
    let snapshot = async {
        let mut db =
            db::connect_sqlite(&root.join("host.sqlite3"), db::Policy::Observation).await?;
        let mut tx = db.begin().await?;
        if !assessment_current_sqlx(&mut tx, &op, parked).await? {
            return Err(STALE);
        }
        let saved: String = sqlx::query_scalar(
            "SELECT authority FROM mission_merge_operations WHERE operation_id=?",
        )
        .bind(&op)
        .fetch_one(&mut *tx)
        .await?;
        let scope: Authority = decode(&saved)?;
        let done = receipts_sqlx(&mut tx, &scope).await?;
        tx.commit().await?;
        Ok((scope, done))
    }
    .await;
    let Ok((scope, done)) = snapshot else {
        return false;
    };
    for (m, p) in scope.members.iter().zip(&scope.input.projects) {
        let expected = root
            .join("missions")
            .join(&scope.input.build.mission_id)
            .join("worktrees")
            .join(&m.project);
        if super::stopping(&stop)
            || m.tree != expected
            || super::git::inspect(m, p, done.get(&m.project), &stop)
                .await
                .is_err()
        {
            return false;
        }
    }
    !super::stopping(&stop)
}
