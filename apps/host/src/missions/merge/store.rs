//! SQLite is the only dispatch authority. No transaction spans Git or Leader I/O.
use std::{collections::BTreeMap, path::Path};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{
    Acceptance, Authority, Conflict, DB, Error, Job, Member, Res, ReviewInput, ReviewVerdict,
    STALE, Service, id,
};
#[cfg(test)]
use crate::builds::db;
#[cfg(not(test))]
use crate::db;
use crate::{builds::git, lifecycle_contract::BuildKey};

pub(crate) const SCHEMA: &str = include_str!("../../../sql/migrations/010e-merge.sql");

fn connect(root: &Path) -> Res<Connection> {
    db::open(root.join("host.sqlite3"), db::Policy::Merge).map_err(Into::into)
}

pub(super) fn park(root: &Path) -> Res<()> {
    connect(root)?.execute(
        "UPDATE mission_merge_operations SET state='recovering'
         WHERE state IN ('queued','running')",
        [],
    )?;
    Ok(())
}

impl Service {
    pub(super) async fn db<T, F>(&self, action: F) -> Res<T>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Res<T> + Send + 'static,
    {
        let root = self.root.clone();
        tokio::task::spawn_blocking(move || {
            let mut db = connect(&root)?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let result = action(&tx)?;
            tx.commit()?;
            Ok(result)
        })
        .await
        .map_err(|_| DB)?
    }

    pub(super) async fn checked<T, F>(&self, job: &Job, action: F) -> Res<T>
    where
        T: Send + 'static,
        F: FnOnce(&Connection, &Job) -> Res<T> + Send + 'static,
    {
        let job = job.clone();
        self.db(move |db| {
            guard(db, &job)?;
            action(db, &job)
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

fn one(n: usize) -> Res<()> {
    if n == 1 { Ok(()) } else { Err(STALE) }
}

fn mission(db: &Connection, mid: &str) -> Res<()> {
    db.query_row(
        "SELECT 1 FROM mission_approvals WHERE mission_id=?",
        [mid],
        |_| Ok(()),
    )
    .optional()?
    .ok_or(Error("mission_not_found"))
}

fn authority(db: &Connection, mid: &str, review: &str, active: bool) -> Res<(Authority, i64)> {
    let row = db.query_row(
        "SELECT b.build_id,b.revision,s.round,s.version,r.input_json,r.verdict_json,a.selection_json
           FROM mission_approvals a JOIN mission_delivery_gate g USING(mission_id)
           JOIN build_authorizations b ON b.mission_id=a.mission_id AND b.build_id=g.build_id
           JOIN lifecycle_state s ON s.build_id=b.build_id
           JOIN lifecycle_reviews r ON r.build_id=s.build_id AND r.round=s.round AND r.review_id=s.review_id
          WHERE a.mission_id=?1 AND r.review_id=?2 AND b.revision=g.approved_revision
            AND b.revision=g.spec_revision AND b.state='ready' AND s.phase='in_review'
            AND s.resume_required=0 AND s.blocker IS ?3 AND r.verdict_json IS NOT NULL",
        params![mid, review, active.then_some("merge_active")],
        |r| Ok((
            BuildKey { mission_id: mid.into(), build_id: r.get(0)?, spec_revision: r.get(1)? },
            r.get::<_, u32>(2)?, r.get::<_, i64>(3)?, r.get::<_, String>(4)?,
            r.get::<_, String>(5)?, r.get::<_, String>(6)?,
        )),
    ).optional()?.ok_or(STALE)?;
    let (key, round, version, input, verdict, leader) = row;
    let input: ReviewInput = decode(&input)?;
    let verdict: ReviewVerdict = decode(&verdict)?;
    if input.build != key
        || input.review_id != review
        || input.round != round
        || id(&key.build_id).ok().as_ref() != Some(&key.build_id)
        || !(1..=8).contains(&input.projects.len())
        || !matches!(&verdict, ReviewVerdict::Passed { summary } if !summary.trim().is_empty())
    {
        return Err(STALE);
    }

    let counts: (usize, usize) = db.query_row(
        "SELECT (SELECT count(*) FROM mission_members WHERE mission_id=?),
                (SELECT count(*) FROM build_members WHERE build_id=?)",
        params![mid, key.build_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let n = input.projects.len();
    if counts != (n, n) {
        return Err(STALE);
    }
    let mut members: Vec<Member> = Vec::new();
    let mut stmt = db.prepare(
        "SELECT m.project_id,m.location,m.base_commit,m.branch,m.path,m.directory_id,
                m.base_branch
           FROM build_members m JOIN mission_members mm ON mm.project_id=m.project_id
          WHERE mm.mission_id=? AND m.build_id=? AND m.state='ready' ORDER BY m.project_id",
    )?;
    let mut rows = stmt.query(params![mid, key.build_id])?;
    for p in &input.projects {
        let row = rows.next()?.ok_or(STALE)?;
        let m = Member {
            project: row.get(0)?,
            location: decode(&row.get::<_, String>(1)?)?,
            base: row.get(2)?,
            branch: row.get(3)?,
            tree: row.get::<_, String>(4)?.into(),
            directory: row.get(5)?,
        };
        if m.project != p.project_id
            || id(&m.project).ok().as_ref() != Some(&m.project)
            || m.branch != format!("sakti/m/{mid}/{}", m.project)
            || !git::branch(&p.target_branch)
            || p.target_branch != row.get::<_, String>(6)?
            || p.target_branch.starts_with("refs/heads/sakti/")
            || !git::oid(&m.base)
            || !git::oid(&p.mission_commit)
            || !git::oid(&p.target_commit)
            || members
                .iter()
                .any(|x| x.location.common == m.location.common)
        {
            return Err(STALE);
        }
        members.push(m);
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

pub(super) fn receipts(db: &Connection, a: &Authority) -> Res<Receipts> {
    let mut result = BTreeMap::new();
    let mut q = db.prepare(
        "SELECT project_id,review_id,target_branch,reviewed_mission_commit,merged_commit
           FROM lifecycle_merged_projects WHERE build_id=?",
    )?;
    let mut rows = q.query([&a.input.build.build_id])?;
    while let Some(row) = rows.next()? {
        let pid: String = row.get(0)?;
        let original: String = row.get(1)?;
        let oid: String = row.get(4)?;
        let p = a
            .input
            .projects
            .iter()
            .find(|p| p.project_id == pid)
            .ok_or(STALE)?;
        if p.target_branch != row.get::<_, String>(2)?
            || p.mission_commit != row.get::<_, String>(3)?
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

fn conflict(db: &Connection, review: &str) -> Res<Option<(String, Conflict)>> {
    let raw = db
        .query_row(
            "SELECT s.project_id,s.evidence_json FROM mission_merge_steps s
           JOIN mission_merge_operations o USING(operation_id)
          WHERE o.review_id=?1 AND s.state='conflict'
            AND NOT EXISTS (SELECT 1 FROM mission_merge_steps t
                JOIN mission_merge_operations n USING(operation_id)
                WHERE n.review_id=?1 AND t.project_id=s.project_id
                  AND t.seq>s.seq AND t.state IN ('accepted','merged'))
          ORDER BY s.seq DESC LIMIT 1",
            [review],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?;
    raw.map(|(p, body)| Ok((p, decode(&body)?))).transpose()
}

pub(super) fn authorize(
    db: &Connection,
    mid: &str,
    request: &str,
    review: &str,
    repair: Option<&str>,
) -> Res<bool> {
    mission(db, mid)?;
    if let Some((prior, pid)) = db
        .query_row(
            "SELECT review_id,repair_project FROM mission_merge_operations
          WHERE mission_id=? AND request_id=?",
            [mid, request],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
        )
        .optional()?
    {
        return if prior == review && pid.as_deref() == repair {
            Ok(false)
        } else {
            Err(Error("idempotency_conflict"))
        };
    }
    db.query_row(
        "SELECT 1 FROM lifecycle_reviews r JOIN build_authorizations b USING(build_id)
          WHERE b.mission_id=? AND r.review_id=?",
        [mid, review],
        |_| Ok(()),
    )
    .optional()?
    .ok_or(Error("review_not_found"))?;
    if let Some(pid) = repair {
        db.query_row(
            "SELECT 1 FROM mission_members WHERE mission_id=? AND project_id=?",
            [mid, pid],
            |_| Ok(()),
        )
        .optional()?
        .ok_or(Error("project_not_found"))?;
    }
    let (a, version) = authority(db, mid, review, false)?;
    if db.query_row(
        "SELECT EXISTS(SELECT 1 FROM mission_merge_steps s JOIN mission_merge_operations o
         USING(operation_id) WHERE o.build_id=? AND s.state='uncertain')",
        [&a.input.build.build_id],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(STALE);
    }
    let results = receipts(db, &a)?;
    let pending = conflict(db, review)?;
    if pending.as_ref().map(|(pid, _)| pid.as_str()) != repair
        || repair.is_some_and(|pid| results.contains_key(pid))
    {
        return Err(STALE);
    }
    let input = &a.input;
    let next = version.checked_add(1).ok_or(STALE)?;
    one(db.execute(
        "UPDATE lifecycle_state SET version=version+1,blocker='merge_active'
          WHERE build_id=? AND phase='in_review' AND round=? AND version=? AND review_id=?
            AND resume_required=0 AND blocker IS NULL",
        params![input.build.build_id, input.round, version, review],
    )?)?;
    let op = Uuid::new_v4().to_string();
    db.execute(
        "INSERT INTO mission_merge_operations(operation_id,mission_id,request_id,build_id,
         review_id,repair_project,authority,claimed_version,state) VALUES(?,?,?,?,?,?,?,?,'queued')",
        params![op, mid, request, input.build.build_id, review, repair, encode(&a)?, next],
    )?;
    if let Some((pid, evidence)) = pending {
        db.execute(
            "INSERT INTO mission_merge_steps(operation_id,project_id,state,evidence_json)
             VALUES(?,?,'repairing',?)",
            params![op, pid, encode(&evidence)?],
        )?;
    }
    Ok(true)
}

/// A Host can be interrupted during its startup audit or observe a concurrently
/// revoked gate. Quarantine the old operation, never weaken a new owner's CAS.
/// Do not let one such journal take down the pump for unrelated Missions.
pub(super) fn quarantine(db: &Connection, job: &Job) -> Res<()> {
    let i = &job.scope.input;
    let changed = db.execute(
        "UPDATE lifecycle_state SET blocker='merge_uncertain',version=version+1
          WHERE build_id=? AND phase='in_review' AND round=? AND review_id=? AND version=?
            AND blocker='merge_active'",
        params![i.build.build_id, i.round, i.review_id, job.version],
    )?;
    db.execute(
        "UPDATE mission_merge_steps SET state='uncertain',error_code='authority_changed'
          WHERE operation_id=? AND state IN ('merging','repairing')",
        [&job.id],
    )?;
    let reason = if changed == 1 {
        "authority_changed"
    } else {
        "ownership_lost"
    };
    one(db.execute(
        "UPDATE mission_merge_operations SET state='needs_attention',reason=?
          WHERE operation_id=? AND state IN ('running','recovering')",
        [reason, &job.id],
    )?)
}

pub(super) fn claim(db: &Connection) -> Res<Option<Job>> {
    let row = db
        .query_row(
            "SELECT operation_id,authority,claimed_version,repair_project,state
          FROM mission_merge_operations WHERE state IN ('recovering','queued')
          ORDER BY state='recovering' DESC,seq LIMIT 1",
            [],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get::<_, String>(4)?,
                ))
            },
        )
        .optional()?;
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
        one(db.execute(
            "UPDATE mission_merge_operations SET state='running' WHERE operation_id=? AND state='queued'",
            [&job.id],
        )?)?;
    }
    Ok(Some(job))
}

fn guard(db: &Connection, job: &Job) -> Res<()> {
    let i = &job.scope.input;
    let (a, v) = authority(db, &i.build.mission_id, &i.review_id, true)?;
    if a != job.scope || v != job.version {
        return Err(STALE);
    }
    db.query_row(
        "SELECT 1 FROM mission_merge_operations WHERE operation_id=?
         AND state IN ('running','recovering') AND claimed_version=?",
        params![job.id, v],
        |_| Ok(()),
    )
    .optional()?
    .ok_or(STALE)
}

pub(super) fn accepted(db: &Connection, job: &Job, pid: &str) -> Res<Option<Acceptance>> {
    let raw = db.query_row(
        "SELECT s.evidence_json FROM mission_merge_steps s JOIN mission_merge_operations o USING(operation_id)
          WHERE o.review_id=? AND s.project_id=? AND s.state='accepted' ORDER BY s.seq DESC LIMIT 1",
        params![job.scope.input.review_id, pid], |r| r.get::<_, String>(0),
    ).optional()?;
    raw.as_deref().map(decode).transpose()
}

pub(super) fn repair_evidence(db: &Connection, job: &Job) -> Res<Conflict> {
    let raw: String = db.query_row(
        "SELECT evidence_json FROM mission_merge_steps WHERE operation_id=? AND state='repairing'",
        [&job.id],
        |r| r.get(0),
    )?;
    decode(&raw)
}

pub(super) fn reject(db: &Connection, job: &Job, index: usize, proof: &Acceptance) -> Res<()> {
    one(db.execute(
        "UPDATE mission_merge_steps SET candidate=?,evidence_json=?
          WHERE operation_id=? AND state='repairing'",
        params![proof.candidate, encode(proof)?, job.id],
    )?)?;
    failure(
        db,
        job,
        index,
        "requires_review",
        None,
        End::Stale("unproven_repair".into()),
    )
}

pub(super) fn accept(db: &Connection, job: &Job, proof: &Acceptance) -> Res<()> {
    one(db.execute(
        "UPDATE mission_merge_steps SET state='accepted',candidate=?,evidence_json=?
         WHERE operation_id=? AND state='repairing'",
        params![proof.candidate, encode(proof)?, job.id],
    )?)?;
    finish(db, job, End::Await)
}

#[derive(Clone)]
pub(super) struct Intent {
    pub index: usize,
    pub candidate: String,
    pub checked_out: bool,
}

pub(super) fn intent(db: &Connection, job: &Job, effect: &Intent) -> Res<()> {
    let p = &job.scope.input.projects[effect.index];
    if receipts(db, &job.scope)?.contains_key(&p.project_id) {
        return Err(STALE);
    }
    db.execute(
        "INSERT INTO mission_merge_steps(operation_id,project_id,state,candidate,checkout_json)
         VALUES(?,?,'merging',?,?)",
        params![
            job.id,
            p.project_id,
            effect.candidate,
            encode(&effect.checked_out)?
        ],
    )?;
    Ok(())
}

pub(super) fn outstanding(db: &Connection, job: &Job) -> Res<Option<Intent>> {
    let row = db
        .query_row(
            "SELECT project_id,candidate,checkout_json FROM mission_merge_steps
          WHERE operation_id=? AND state='merging'",
            [&job.id],
            |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get::<_, String>(2)?)),
        )
        .optional()?;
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

pub(super) fn confirm(db: &Connection, job: &Job, effect: &Intent) -> Res<()> {
    let input = &job.scope.input;
    let p = &input.projects[effect.index];
    one(db.execute(
        "UPDATE mission_merge_steps SET state='merged'
          WHERE operation_id=? AND project_id=? AND state='merging' AND candidate=?",
        params![job.id, p.project_id, effect.candidate],
    )?)?;
    db.execute(
        "INSERT INTO lifecycle_merged_projects(build_id,project_id,review_id,
         target_branch,reviewed_mission_commit,merged_commit) VALUES(?,?,?,?,?,?)",
        params![
            input.build.build_id,
            p.project_id,
            input.review_id,
            p.target_branch,
            p.mission_commit,
            effect.candidate
        ],
    )?;
    Ok(())
}

pub(super) enum End {
    Await,
    Done,
    Stale(String),
    Attention(String),
    Uncertain,
}

pub(super) fn failure(
    db: &Connection,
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
    db.execute(
        "UPDATE mission_merge_steps SET state='aborted',error_code='approval_cancelled'
          WHERE operation_id=? AND project_id!=? AND state IN ('merging','repairing')",
        params![job.id, pid],
    )?;
    if db.execute(
        "UPDATE mission_merge_steps SET state=?,error_code=?
          WHERE operation_id=? AND project_id=? AND state IN ('merging','repairing')",
        params![state, code, job.id, pid],
    )? == 0
    {
        db.execute(
            "INSERT INTO mission_merge_steps(operation_id,project_id,state,error_code,evidence_json)
             VALUES(?,?,?,?,?) ON CONFLICT(operation_id,project_id) DO NOTHING",
            params![job.id, pid, state, code, conflict.map(encode).transpose()?],
        )?;
    }
    finish(db, job, end)
}

pub(super) fn finish(db: &Connection, job: &Job, end: End) -> Res<()> {
    let input = &job.scope.input;
    let (state, phase, reason, blocker) = match &end {
        End::Await => ("awaiting_approval", "in_review", None, None),
        End::Done => {
            if receipts(db, &job.scope)?.len() != input.projects.len()
                || conflict(db, &input.review_id)?.is_some()
                || outstanding(db, job)?.is_some()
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
    one(db.execute(
        "UPDATE lifecycle_state SET phase=?,version=version+1,blocker=?,review_id=?
          WHERE build_id=? AND phase='in_review' AND round=? AND version=? AND review_id=?
            AND blocker='merge_active' AND resume_required=0",
        params![
            phase,
            blocker,
            (phase != "build").then_some(&input.review_id),
            input.build.build_id,
            input.round,
            job.version,
            input.review_id
        ],
    )?)?;
    one(db.execute(
        "UPDATE mission_merge_operations SET state=?,reason=?
          WHERE operation_id=? AND state IN ('running','recovering')",
        params![state, reason, job.id],
    )?)
}

pub(super) fn snapshot(db: &Connection, mid: &str) -> Res<Value> {
    mission(db, mid)?;
    let row = db
        .query_row(
            "SELECT s.phase,s.review_id,s.build_id FROM mission_delivery_gate g
         JOIN lifecycle_state s USING(build_id) WHERE g.mission_id=?",
            [mid],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?;
    let empty = || json!({"state":"waiting","review_id":null,"operation_id":null,"projects":[]});
    let Some((phase, current, bid)) = row else {
        return Ok(empty());
    };
    let op = db
        .query_row(
            "SELECT operation_id,state,review_id FROM mission_merge_operations
          WHERE build_id=?1 AND (?2 IS NULL OR review_id=?2) ORDER BY seq DESC LIMIT 1",
            params![bid, current],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?;
    let Some(rid) = current.as_ref().or_else(|| op.as_ref().map(|x| &x.2)) else {
        return Ok(empty());
    };
    let input: ReviewInput = decode(&db.query_row(
        "SELECT input_json FROM lifecycle_reviews WHERE review_id=? AND build_id=?",
        [rid, &bid],
        |r| r.get::<_, String>(0),
    )?)?;
    let state = match (phase.as_str(), op.as_ref().map(|o| o.1.as_str())) {
        ("done", _) => "done",
        ("in_review", None) => "awaiting_approval",
        ("in_review", Some("recovering")) => "running",
        ("in_review", Some(s)) => s,
        _ => "waiting",
    };
    let mut projects = Vec::new();
    for p in input.projects {
        let merged: Option<String> = db.query_row(
            "SELECT merged_commit FROM lifecycle_merged_projects WHERE build_id=? AND project_id=?",
            params![bid, p.project_id], |r| r.get(0),
        ).optional()?;
        let step = db.query_row(
            "SELECT s.state,s.error_code FROM mission_merge_steps s JOIN mission_merge_operations o USING(operation_id)
              WHERE o.review_id=? AND s.project_id=? ORDER BY s.seq DESC LIMIT 1",
            params![rid, p.project_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
        ).optional()?;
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
    let mut body = json!({"review_id":current,"operation_id":op.as_ref().map(|o| &o.0),"state":state,
        "projects":projects});
    if let Some((id,_,_))=&op
        && db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='assessment_advisories')",[],|r|r.get::<_,bool>(0))? {
        let history=db.prepare("SELECT a.id,a.previous,a.state,a.partial FROM assessment_attempts a JOIN assessment_sessions s ON s.id=a.session
            WHERE s.parent=? AND s.kind='merge' ORDER BY a.rowid")?.query_map([id],|r|Ok(json!({"attempt_id":r.get::<_,String>(0)?,
                "previous_attempt_id":r.get::<_,Option<String>>(1)?,"state":r.get::<_,String>(2)?,"text":r.get::<_,String>(3)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
        if !history.is_empty(){body["assessment_attempts"]=json!(history);}
        if assessment_input(db,id,true)?.is_some()
            && let Some(raw)=db.query_row("SELECT result FROM assessment_advisories WHERE parent=?",[id],|r|r.get::<_,String>(0)).optional()?{
            body["assessment_advice"]=decode::<Value>(&raw)?;
        }
    }
    Ok(body)
}

/// Rebuild the exact advisory input without taking merge authority. A resumed assessment
/// accepts only the parked operation's immediate successor version, never a later approval.
pub(crate) fn assessment_input(
    db: &Connection,
    op: &str,
    parked: bool,
) -> rusqlite::Result<Option<(super::RepairRequest, String)>> {
    let row=db.query_row("SELECT o.mission_id,o.review_id,o.authority,o.claimed_version,o.repair_project,s.evidence_json
        FROM mission_merge_operations o JOIN mission_merge_steps s ON s.operation_id=o.operation_id AND s.project_id=o.repair_project
        WHERE o.operation_id=?1 AND ((?2=0 AND o.state='running' AND s.state='repairing')
            OR (?2=1 AND o.state='awaiting_approval' AND s.state='aborted' AND s.error_code='assessment_parked'))
        AND NOT EXISTS(SELECT 1 FROM mission_merge_operations newer WHERE newer.build_id=o.build_id AND newer.seq>o.seq)",
        params![op,parked],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,i64>(3)?,
            r.get::<_,String>(4)?,r.get::<_,String>(5)?))).optional()?;
    let Some((mid, review, raw, claimed, project, evidence)) = row else {
        return Ok(None);
    };
    let (current, version) = match authority(db, &mid, &review, !parked) {
        Ok(a) => a,
        Err(e) if e.0 == DB.0 => return Err(rusqlite::Error::InvalidQuery),
        Err(_) => return Ok(None),
    };
    let saved: Authority = serde_json::from_str(&raw).map_err(|_| rusqlite::Error::InvalidQuery)?;
    if current != saved || Some(version) != claimed.checked_add(i64::from(parked)) {
        return Ok(None);
    }
    let evidence: super::Conflict =
        serde_json::from_str(&evidence).map_err(|_| rusqlite::Error::InvalidQuery)?;
    let receipts = match receipts(db, &current) {
        Ok(r) => r,
        Err(e) if e.0 == DB.0 => return Err(rusqlite::Error::InvalidQuery),
        Err(_) => return Ok(None),
    };
    if receipts.contains_key(&project) {
        return Ok(None);
    }
    let authority = serde_json::to_string(&(claimed, raw, receipts))
        .map_err(|_| rusqlite::Error::InvalidQuery)?;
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
    let data = root.clone();
    let snapshot = tokio::task::spawn_blocking(move || -> Res<_> {
        let mut db = connect(&data)?;
        let tx = db.transaction()?;
        if assessment_input(&tx, &op, parked)?.is_none() {
            return Err(STALE);
        }
        let saved: String = tx.query_row(
            "SELECT authority FROM mission_merge_operations WHERE operation_id=?",
            [&op],
            |r| r.get(0),
        )?;
        let scope: Authority = decode(&saved)?;
        let done = receipts(&tx, &scope)?;
        tx.commit()?;
        Ok((scope, done))
    })
    .await;
    let Ok(Ok((scope, done))) = snapshot else {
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
