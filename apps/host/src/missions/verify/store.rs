//! SQLite authority. Evidence is produced between read and write snapshots.
//! Every writer compares the entire observed ledger, not just the last phase.
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use sakti_protocol::{AgentSelection, ProposalProject, SpecificationOrigin, SpecificationRevision};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Action, DB, Fault, Res, STALE, chat, git, id, review, uuid};
#[cfg(test)]
use crate::builds::db;
#[cfg(not(test))]
use crate::db;
use crate::{
    builds::git::{branch, oid},
    lifecycle_contract::{
        BuildKey, RequestId, ReviewFinding, ReviewInput, ReviewVerdict, SliceDeclaration,
    },
};

pub(crate) const SCHEMA: &str = include_str!("../../../sql/migrations/010d-verify.sql");

pub(super) fn connect(root: &Path) -> Res<Connection> {
    db::open(root.join("host.sqlite3"), db::Policy::Delivery).map_err(Into::into)
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Gate {
    pub build: String,
    phase: String,
    pub round: u32,
    version: i64,
    pub review: Option<String>,
    pub parked: bool,
    blocker: Option<String>,
}

impl Gate {
    fn change(
        &self,
        db: &Connection,
        phase: &str,
        round: u32,
        review: Option<&str>,
        blocker: Option<&str>,
    ) -> Res<()> {
        if db.execute(
            "UPDATE lifecycle_state SET phase=?,round=?,review_id=?,blocker=?,version=version+1
             WHERE build_id=? AND phase=? AND round=? AND version=? AND review_id IS ?
               AND blocker IS ? AND resume_required=? AND version<9223372036854775807",
            params![
                phase,
                round,
                review,
                blocker,
                self.build,
                self.phase,
                self.round,
                self.version,
                self.review,
                self.blocker,
                self.parked
            ],
        )? != 1
        {
            return Err(STALE);
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub(super) struct Member {
    pub id: String,
    pub target: String,
    pub base: String,
    pub branch: String,
    pub location: String,
    pub directory: String,
    pub path: String,
    pub head: String,
    pub merged: Option<String>,
    proof: Option<(ReviewInput, ReviewVerdict, String)>,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
struct Receipt {
    slice: String,
    project: String,
    attempt: String,
    base: String,
    result: String,
    before: String,
    after: String,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub(super) struct Ledger {
    pub key: BuildKey,
    pub spec: SpecificationRevision,
    pub leader: AgentSelection,
    pub members: Vec<Member>,
    pub graph: Vec<SliceDeclaration>,
    receipts: Vec<Receipt>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Original {
    slices: Vec<SliceDeclaration>,
}

fn ledger(db: &Connection, m: &str, g: &Gate) -> Res<Option<Ledger>> {
    let b = &g.build;
    if crate::work_slices::adjustment::pending(db, b)? {
        return Ok(None);
    }
    let Some((revision, frozen, selection, origin, source, content, graph, count)) = db.query_row(
        "SELECT b.revision,b.specification,a.selection_json,r.origin,r.source_turn_id,
                r.content,s.graph,(SELECT count(*) FROM mission_members WHERE mission_id=b.mission_id)
         FROM build_authorizations b JOIN mission_delivery_gate d USING(mission_id,build_id)
         JOIN mission_approvals a USING(mission_id)
         JOIN specify_approvals p ON p.mission_id=b.mission_id AND p.revision=b.revision
         JOIN specify_revisions r ON r.mission_id=b.mission_id AND r.revision=b.revision
         JOIN slice_generations s USING(build_id)
         WHERE b.mission_id=? AND b.build_id=? AND b.state='ready' AND s.state='ready'
           AND d.approved_revision=b.revision AND d.spec_revision=b.revision
           AND NOT EXISTS(SELECT 1 FROM build_members WHERE build_id=b.build_id AND state!='ready')
           AND NOT EXISTS(SELECT 1 FROM lifecycle_worker_attempts WHERE build_id=b.build_id
               AND state NOT IN ('completed','failed','cancelled','interrupted'))
           AND (SELECT count(*) FROM build_members WHERE build_id=b.build_id)=
               (SELECT count(*) FROM mission_members WHERE mission_id=b.mission_id)",
        params![m, b],
        |r| Ok((r.get::<_, u32>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?,
                r.get::<_, String>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, String>(5)?,
                r.get::<_, String>(6)?, r.get::<_, usize>(7)?)),
    ).optional()? else {
        return Ok(None);
    };
    if !id(m) || !id(b) || !(1..=8).contains(&count) {
        return Ok(None);
    }
    let spec: SpecificationRevision = serde_json::from_str(&frozen)?;
    let leader: AgentSelection = serde_json::from_str(&selection)?;
    let expected = match spec.origin {
        SpecificationOrigin::Leader => "leader",
        SpecificationOrigin::User => "user",
    };
    if spec.mission_id != m
        || spec.revision != revision
        || spec.source_turn_id != source
        || origin != expected
        || spec.content != serde_json::from_str::<sakti_protocol::SpecificationContent>(&content)?
        || !review::valid_selection(&leader)
    {
        return Ok(None);
    }

    let mut members = Vec::new();
    let mut stmt = db.prepare(
        "SELECT t.project_id,t.base_branch,t.base_commit,t.branch,t.location,t.directory_id,
                t.path,a.project_json,x.review_id,x.target_branch,
                x.reviewed_mission_commit,x.merged_commit,v.input_json,v.verdict_json
         FROM build_members t JOIN mission_members a ON a.mission_id=? AND a.project_id=t.project_id
         LEFT JOIN lifecycle_merged_projects x USING(build_id,project_id)
         LEFT JOIN lifecycle_reviews v ON v.review_id=x.review_id AND v.build_id=t.build_id
         WHERE t.build_id=? ORDER BY t.project_id",
    )?;
    let mut rows = stmt.query(params![m, b])?;
    let key = BuildKey {
        mission_id: m.into(),
        build_id: b.clone(),
        spec_revision: revision,
    };
    while let Some(r) = rows.next()? {
        let mut member = Member {
            id: r.get(0)?,
            target: r.get(1)?,
            base: r.get(2)?,
            branch: r.get(3)?,
            location: r.get(4)?,
            directory: r.get(5)?,
            path: r.get(6)?,
            head: r.get(2)?,
            merged: r.get(11)?,
            proof: None,
        };
        let project: ProposalProject = serde_json::from_str(&r.get::<_, String>(7)?)?;
        if !id(&member.id)
            || project.project_id != member.id
            || project.base_branch != member.target
            || !branch(&member.target)
            || !oid(&member.base)
            || member.branch != format!("sakti/m/{m}/{}", member.id)
            || member.target == format!("refs/heads/{}", member.branch)
        {
            return Ok(None);
        }
        if let Some(merged) = &member.merged {
            let rid: String = r.get(8)?;
            let input: ReviewInput = serde_json::from_str(&r.get::<_, String>(12)?)?;
            let verdict: ReviewVerdict = serde_json::from_str(&r.get::<_, String>(13)?)?;
            let reviewed: String = r.get(10)?;
            if !id(&rid)
                || !oid(merged)
                || input.review_id != rid
                || input.build != key
                || input.round > g.round
                || member.target != r.get::<_, String>(9)?
                || !matches!(&verdict, ReviewVerdict::Passed { summary } if !summary.trim().is_empty())
                || !input.projects.iter().any(|p| {
                    p.project_id == member.id
                        && p.target_branch == member.target
                        && p.mission_commit == reviewed
                        && p.merged_commit.is_none()
                })
            {
                return Ok(None);
            }
            member.proof = Some((input, verdict, reviewed));
        }
        members.push(member);
    }
    if members.len() != count {
        return Ok(None);
    }

    use crate::work_slices::{store as slices, toolkit};
    let retired = toolkit::retired_ids(db, b)?;
    let mut retired_current = 0;
    let mut accepted = Vec::new();
    if !retired.is_empty() {
        let slices::Lookup::Found(projected) = slices::lookup(db, m)? else {
            return Ok(None);
        };
        if projected.build_id != *b || projected.graph_state != "ready" {
            return Ok(None);
        }
        let mut accounted = 0;
        for item in &projected.slices {
            if item.retired {
                let Some(current) = toolkit::retired_settled(db, b, item)? else {
                    return Ok(None);
                };
                accounted += 1;
                retired_current += usize::from(current);
            } else if item.state != "prepared" {
                return Ok(None);
            } else {
                accepted.push(item.slice());
            }
        }
        if accounted != retired.len() || accepted.is_empty() {
            return Ok(None);
        }
    } else {
        if db.query_row(
            "SELECT EXISTS(SELECT 1 FROM slice_attempts WHERE build_id=? AND state!='prepared')",
            [b],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(None);
        }
        // Preserve the original per-round Verify validation when no Build
        // replan changed the effective DAG.
        let Some(Original { slices: original }) = review::parse(&graph) else {
            return Ok(None);
        };
        if !review::extend(&mut accepted, original, &members, false) {
            return Ok(None);
        }
        let mut q = db.prepare(
            "SELECT round,graph_json FROM lifecycle_rework WHERE build_id=? ORDER BY round",
        )?;
        let mut rows = q.query([b])?;
        let mut round = 1u32;
        while let Some(r) = rows.next()? {
            round = round.checked_add(1).ok_or(DB)?;
            let Some(extra) = review::parse(&r.get::<_, String>(1)?) else {
                return Ok(None);
            };
            if round != r.get::<_, u32>(0)?
                || !review::extend(&mut accepted, extra, &members, false)
            {
                return Ok(None);
            }
        }
        if round != g.round {
            return Ok(None);
        }
    }

    // Integration appends immutable receipts in commit order. A joined completion
    // must belong to the current winner; no guessed success from a Git tip.
    let mut stmt = db.prepare(
        "SELECT i.slice_id,i.project_id,i.attempt_id,w.base_commit,c.result_commit,
                i.previous_mission_commit,i.mission_commit
         FROM lifecycle_integrations i
         JOIN lifecycle_current_workers u USING(build_id,slice_id,project_id,attempt_id)
         JOIN lifecycle_worker_attempts w USING(build_id,slice_id,project_id,attempt_id)
         JOIN lifecycle_completed_attempts c USING(attempt_id)
         WHERE i.build_id=? AND w.state='completed' ORDER BY i.rowid",
    )?;
    let receipts = stmt
        .query_map([b], |r| {
            Ok(Receipt {
                slice: r.get(0)?,
                project: r.get(1)?,
                attempt: r.get(2)?,
                base: r.get(3)?,
                result: r.get(4)?,
                before: r.get(5)?,
                after: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let counts: (usize, usize) = db.query_row(
        "SELECT (SELECT count(*) FROM lifecycle_current_workers WHERE build_id=?),
                (SELECT count(*) FROM lifecycle_integrations WHERE build_id=?)",
        params![b, b],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if receipts.len() != accepted.len()
        || counts != (accepted.len() + retired_current, accepted.len())
    {
        return Ok(None);
    }
    for r in &receipts {
        let Some(member) = members.iter_mut().find(|t| t.id == r.project) else {
            return Ok(None);
        };
        if !accepted
            .iter()
            .any(|s| s.id == r.slice && s.project_id == r.project)
            || !id(&r.attempt)
            || member.head != r.before
            || [&r.base, &r.result, &r.after]
                .iter()
                .any(|s| !oid(s) || s.len() != member.base.len())
        {
            return Ok(None);
        }
        member.head.clone_from(&r.after);
    }
    for member in &members {
        if let Some((input, _, reviewed)) = &member.proof
            && (reviewed != &member.head
                || input.projects.len() != members.len()
                || input.projects.iter().zip(&members).any(|(p, t)| {
                    p.project_id != t.id
                        || p.target_branch != t.target
                        || !oid(&p.target_commit)
                        || !oid(&p.mission_commit)
                }))
        {
            return Ok(None);
        }
    }
    Ok(Some(Ledger {
        key,
        spec,
        leader,
        members,
        graph: accepted,
        receipts,
    }))
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Run {
    pub id: String,
    pub leader: bool,
    pub state: String,
    pub direction: Option<String>,
    pub reviewer: Option<AgentSelection>,
    pub follow_up: Option<chat::FollowUp>,
    pub logical_root: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Snapshot {
    pub mission: String,
    pub gate: Gate,
    pub ledger: Option<Ledger>,
    pub run: Option<Run>,
    pub input: Option<ReviewInput>,
    pub verdict: Option<ReviewVerdict>,
    pub seal: Option<String>,
}

impl Snapshot {
    pub fn ready(&self) -> bool {
        self.gate.phase == "build"
            && self.gate.blocker.is_none()
            && self.gate.review.is_none()
            && !self.gate.parked
    }

    pub fn reviewer(&self) -> Res<&AgentSelection> {
        let run = self.run.as_ref().ok_or(STALE)?;
        Ok(run
            .reviewer
            .as_ref()
            .unwrap_or(&self.ledger.as_ref().ok_or(STALE)?.leader))
    }

    pub fn owns(&self, run: &Run) -> bool {
        if run.leader {
            self.gate.phase == "build" && self.gate.blocker.as_deref() == Some("verify_rework")
        } else {
            self.gate.phase == "verify" && self.gate.blocker.is_none() && self.verdict.is_none()
        }
    }

    pub fn queued(&self) -> bool {
        !self.gate.parked
            && self
                .run
                .as_ref()
                .is_some_and(|r| r.state == "queued" && self.owns(r))
    }

    pub fn matches(&self, p: &git::Pins) -> bool {
        self.input.as_ref() == Some(&p.input)
            && self.seal.as_ref() == Some(&p.seal)
            && self
                .run
                .as_ref()
                .and_then(|r| r.follow_up.as_ref())
                .is_none_or(|question| question.authorized)
    }

    pub(super) fn check(&self, db: &Connection) -> Res<()> {
        if load(db, &self.mission)?.as_ref() != Some(self) {
            return Err(STALE);
        }
        Ok(())
    }

    pub fn findings(&self) -> Vec<ReviewFinding> {
        match &self.verdict {
            Some(ReviewVerdict::Findings { findings }) => findings.clone(),
            _ => Vec::new(),
        }
    }
}

pub(super) fn load(db: &Connection, mission: &str) -> Res<Option<Snapshot>> {
    let gate = db
        .query_row(
            "SELECT s.build_id,s.phase,s.round,s.version,s.review_id,s.resume_required,s.blocker
         FROM lifecycle_state s JOIN build_authorizations b USING(build_id) WHERE b.mission_id=?",
            [mission],
            |r| {
                Ok(Gate {
                    build: r.get(0)?,
                    phase: r.get(1)?,
                    round: r.get(2)?,
                    version: r.get(3)?,
                    review: r.get(4)?,
                    parked: r.get(5)?,
                    blocker: r.get(6)?,
                })
            },
        )
        .optional()?;
    let Some(gate) = gate else { return Ok(None) };
    let ledger = ledger(db, mission, &gate)?;
    let (mut input, mut verdict, mut seal, mut run) = (None, None, None, None);
    if let Some(rid) = &gate.review {
        let (raw, result, digest): (String, Option<String>, Option<String>) = db.query_row(
            "SELECT input_json,verdict_json,seal FROM lifecycle_reviews
             LEFT JOIN verify_inputs USING(review_id) WHERE review_id=? AND build_id=? AND round=?",
            params![rid, gate.build, gate.round],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        input = Some(serde_json::from_str(&raw)?);
        verdict = result.as_deref().map(serde_json::from_str).transpose()?;
        seal = digest;
        run = db
            .query_row(
                "SELECT run_id,kind='leader',state,direction FROM verify_runs
             WHERE review_id=? ORDER BY seq DESC LIMIT 1",
                [rid],
                |r| {
                    Ok(Run {
                        id: r.get(0)?,
                        leader: r.get(1)?,
                        state: r.get(2)?,
                        direction: r.get(3)?,
                        reviewer: None,
                        follow_up: None,
                        logical_root: None,
                    })
                },
            )
            .optional()?;
        if let Some(run) = &mut run
            && !run.leader
            && reviewer_schema(db)?
        {
            let binding: Option<String> = db
                .query_row(
                    "SELECT selection_json FROM verify_reviewer_bindings WHERE run_id=?",
                    [&run.id],
                    |r| r.get(0),
                )
                .optional()?;
            run.reviewer = binding.as_deref().map(serde_json::from_str).transpose()?;
        }
    }
    if let Some(run) = run.as_mut().filter(|r| !r.leader) {
        run.logical_root = db
            .query_row(
                "SELECT root_run_id FROM verify_native_successors WHERE successor=?",
                [&run.id],
                |r| r.get(0),
            )
            .optional()?;
    }
    let mut snapshot = Snapshot {
        mission: mission.into(),
        gate,
        ledger,
        input,
        verdict,
        seal,
        run,
    };
    if snapshot.run.as_ref().is_some_and(|r| !r.leader) {
        let assigned = chat::assigned(db, &snapshot)?;
        snapshot.run.as_mut().ok_or(DB)?.follow_up = assigned;
    }
    Ok(Some(snapshot))
}

pub(super) fn pending(db: &Connection) -> Res<Vec<String>> {
    let mut q = db.prepare(
        "SELECT b.mission_id FROM lifecycle_state s JOIN build_authorizations b USING(build_id)
         WHERE s.resume_required=0 AND
         ((s.phase='build' AND s.blocker IS NULL AND s.review_id IS NULL) OR
          (s.phase IN ('build','verify') AND EXISTS
            (SELECT 1 FROM verify_runs WHERE review_id=s.review_id AND state='queued')))
         ORDER BY b.rowid",
    )?;
    Ok(q.query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

fn reviewer_schema(db: &Connection) -> Res<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='verify_reviewer_bindings')",
        [],
        |r| r.get(0),
    )?)
}

pub(super) fn enqueue(
    db: &Connection,
    rid: &str,
    leader: bool,
    direction: Option<&str>,
    reviewer: Option<&AgentSelection>,
) -> Res<String> {
    let run = uuid();
    db.execute(
        "INSERT INTO verify_runs(run_id,review_id,kind,direction,state) VALUES(?,?,?,?,'queued')",
        params![
            run,
            rid,
            if leader { "leader" } else { "review" },
            direction
        ],
    )?;
    if let Some(selection) = reviewer
        && !leader
        && reviewer_schema(db)?
    {
        db.execute(
            "INSERT INTO verify_reviewer_bindings(run_id,selection_json) VALUES(?,?)",
            params![run, serde_json::to_string(selection)?],
        )?;
    }
    Ok(run)
}

pub(super) fn queue(
    db: &Connection,
    s: &Snapshot,
    pins: Result<git::Pins, git::Blocked>,
) -> Res<()> {
    s.check(db)?;
    let g = &s.gate;
    if !s.ready() {
        return Err(STALE);
    }
    let mut p = match pins {
        Err(e) => {
            db.execute(
                "INSERT INTO verify_waiting VALUES(?,?,?) ON CONFLICT(build_id) DO UPDATE SET
                 error_code=excluded.error_code,project_id=excluded.project_id",
                params![g.build, e.code, e.project],
            )?;
            return Ok(());
        }
        Ok(p) => p,
    };
    db.execute("DELETE FROM verify_waiting WHERE build_id=?", [&g.build])?;
    let prior: Option<String> = db.query_row(
        "SELECT review_id FROM lifecycle_reviews JOIN verify_inputs USING(review_id)
         WHERE build_id=? AND round=? AND seal=? AND verdict_json IS NULL ORDER BY lifecycle_reviews.rowid DESC LIMIT 1",
        params![g.build, g.round, p.seal], |r| r.get(0),
    ).optional()?;
    let restored = prior.is_some();
    if let Some(review_id) = prior {
        p.input.review_id = review_id;
    } else {
        db.execute(
            "INSERT INTO lifecycle_reviews VALUES(?,?,?,?,NULL)",
            params![
                p.input.review_id,
                g.build,
                g.round,
                serde_json::to_string(&p.input)?
            ],
        )?;
        db.execute(
            "INSERT INTO verify_inputs VALUES(?,?)",
            params![p.input.review_id, p.seal],
        )?;
    }
    g.change(db, "verify", g.round, Some(&p.input.review_id), None)?;
    // If invalidation temporarily hid this very seal, re-expose the failed
    // attempt. Only explicit Retry may authorize its unresolved questions.
    // A temporarily missing ledger/dirty worktree must not convert an old
    // ambiguous offer into a new automatic attempt when the same pins return.
    if (restored && db.query_row(
        "SELECT EXISTS(SELECT 1 FROM verify_runs WHERE review_id=? AND kind='review' AND state IN ('failed','interrupted'))",
        [&p.input.review_id], |r| r.get::<_,bool>(0))?)
        || chat::next(db, &p.input.review_id)?.is_some() {
        return Ok(());
    }
    let ledger = s.ledger.as_ref().ok_or(STALE)?;
    let selected = crate::agents::role_selection(db, "verify")?;
    enqueue(
        db,
        &p.input.review_id,
        false,
        None,
        Some(selected.as_ref().unwrap_or(&ledger.leader)),
    )?;
    Ok(())
}

pub(super) fn claim(db: &Connection, s: &Snapshot) -> Res<()> {
    s.check(db)?;
    let run = s.run.as_ref().ok_or(STALE)?;
    if !s.queued()
        || db.execute(
            "UPDATE verify_runs SET state='running' WHERE run_id=? AND state='queued'",
            [&run.id],
        )? != 1
    {
        return Err(STALE);
    }
    Ok(())
}

pub(super) fn append(db: &Connection, run: &str, delta: &str) -> Res<()> {
    if db.execute(
        "UPDATE verify_runs SET partial_text=partial_text||? WHERE run_id=? AND state='running'",
        params![delta, run],
    )? != 1
    {
        return Err(STALE);
    }
    Ok(())
}

fn terminal(db: &Connection, run: &Run, state: &str, code: Option<&str>, sent: bool) -> Res<()> {
    if db.execute(
        "UPDATE verify_runs SET state=?,error_code=?,dispatch=? WHERE run_id=? AND state=?",
        params![
            state,
            code,
            if sent { "dispatched" } else { "not_dispatched" },
            run.id,
            run.state
        ],
    )? != 1
    {
        return Err(STALE);
    }
    Ok(())
}

pub(super) fn invalidate(db: &Connection, s: &Snapshot) -> Res<()> {
    let run = s.run.as_ref().ok_or(STALE)?;
    let now = load(db, &s.mission)?.ok_or(STALE)?;
    if now.gate != s.gate || now.run != s.run || !s.owns(run) {
        return Err(STALE);
    }
    if matches!(run.state.as_str(), "queued" | "running") {
        terminal(
            db,
            run,
            "failed",
            Some("stale_state"),
            run.state == "running",
        )?;
    }
    // A stale Leader cannot authorize a new graph or silently drop findings.
    if run.leader {
        s.gate.change(
            db,
            "build",
            s.gate.round,
            s.gate.review.as_deref(),
            Some("verify_stale"),
        )
    } else {
        s.gate.change(db, "build", s.gate.round, None, None)
    }
}

fn window(db: &Connection, build: &str) -> Res<(u32, u32, Option<String>)> {
    Ok(db
        .query_row(
            "SELECT start_round,allowance,direction FROM verify_windows WHERE build_id=?",
            [build],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .unwrap_or((1, 3, None)))
}

fn normalize(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

fn finding_signature(db: &Connection, s: &Snapshot) -> Res<Option<String>> {
    if let Some(review_id) = &s.gate.review {
        let receipt: Option<String> = db.query_row(
            "SELECT c.receipt_json FROM verify_check_receipts c JOIN verify_runs r USING(run_id)
             WHERE r.review_id=? AND r.kind='review' AND r.state='findings'
               AND r.dispatch='not_dispatched' ORDER BY r.seq DESC LIMIT 1",
            [review_id], |r| r.get(0),
        ).optional()?;
        if let Some(receipt) = receipt {
            let receipt: super::check::Receipt = serde_json::from_str(&receipt)?;
            let identity = receipt.failure_identity().ok_or(DB)?;
            // An updated candidate or diagnostic excerpt does not change the
            // outcome of the same approved baseline check.
            return Ok(Some(serde_json::to_string(
                &json!({"approved_check_failure":identity}),
            )?));
        }
    }
    let mut findings = s
        .findings()
        .iter()
        .map(|f| {
            (
                f.project_id.clone(),
                normalize(&f.summary),
                normalize(&f.evidence),
            )
        })
        .collect::<Vec<_>>();
    findings.sort();
    findings.dedup();
    if findings.is_empty() {
        return Ok(None);
    }
    Ok(Some(serde_json::to_string(&findings)?))
}

type Objectives = std::collections::BTreeSet<(String, String)>;

fn prior_objectives(db: &Connection, s: &Snapshot, start: u32, signature: &str) -> Res<Objectives> {
    let mut prior = Objectives::new();
    let mut q = db.prepare(
        "SELECT objectives FROM verify_rounds WHERE build_id=? AND round>? AND findings=?",
    )?;
    let mut rows = q.query(params![s.gate.build, start, signature])?;
    while let Some(row) = rows.next()? {
        prior.extend(serde_json::from_str::<Objectives>(
            &row.get::<_, String>(0)?,
        )?);
    }
    Ok(prior)
}

pub(super) fn repair_history(db: &Connection, s: &Snapshot) -> Res<Vec<(String, String)>> {
    let Some(signature) = finding_signature(db, s)? else {
        return Ok(Vec::new());
    };
    let start = window(db, &s.gate.build)?.0;
    let mut remaining = 4096usize;
    let mut history = Vec::new();
    for objective in prior_objectives(db, s, start, &signature)? {
        let cost = serde_json::to_vec(&objective)?.len() + 1;
        let Some(next) = remaining.checked_sub(cost) else {
            break;
        };
        remaining = next;
        history.push(objective);
    }
    Ok(history)
}

fn accept_graph(db: &Connection, s: &Snapshot, run: &Run, graph: Vec<SliceDeclaration>) -> Res<()> {
    let l = s.ledger.as_ref().ok_or(STALE)?;
    let g = &s.gate;
    let reject = |reason| -> Res<()> {
        terminal(db, run, "failed", Some(reason), true)?;
        g.change(db, "build", g.round, g.review.as_deref(), Some(reason))
    };
    let (start, budget, _) = window(db, &g.build)?;
    if g.round.checked_sub(start).is_none_or(|n| n >= budget) {
        return reject("verify_budget");
    }
    let retired = crate::work_slices::toolkit::retired_ids(db, &g.build)?;
    let mut all = l.graph.clone();
    if graph.iter().any(|d| retired.contains(&d.id))
        || !review::extend(&mut all, graph.clone(), &l.members, true)
    {
        return reject("verify_invalid_graph");
    }
    let signature = finding_signature(db, s)?;
    let objectives: std::collections::BTreeSet<_> = graph
        .iter()
        .map(|d| (d.project_id.clone(), normalize(&d.objective)))
        .collect();
    if let Some(signature) = &signature
        && objectives.is_subset(&prior_objectives(db, s, start, signature)?)
    {
        return reject("verify_no_progress");
    }
    let next = g.round.checked_add(1).ok_or(DB)?;
    db.execute(
        "INSERT INTO lifecycle_rework VALUES(?,?,?)",
        params![g.build, next, serde_json::to_string(&graph)?],
    )?;
    db.execute(
        "INSERT INTO verify_rounds VALUES(?,?,?,?,?)",
        params![
            g.build,
            next,
            run.id,
            signature.as_deref().unwrap_or("[]"),
            serde_json::to_string(&objectives)?
        ],
    )?;
    terminal(db, run, "accepted", None, true)?;
    g.change(db, "build", next, None, None)
}

pub(super) fn finish(
    db: &Connection,
    s: &Snapshot,
    outcome: review::Outcome,
    current: bool,
    shutdown: bool,
) -> Res<()> {
    let run = s.run.as_ref().ok_or(DB)?;
    let now = load(db, &s.mission)?.ok_or(STALE)?;
    if run.state != "running" || !s.owns(run) {
        return Err(STALE);
    }
    if now.run != s.run {
        // Release only our own still-running journal entry. The replacement
        // gate, claim and verdict belong to a different invocation.
        return terminal(db, run, "interrupted", Some("stale_state"), true);
    }
    if shutdown || now.gate != s.gate {
        return terminal(db, run, "interrupted", Some("host_interrupted"), true);
    }
    if !current || &now != s {
        return invalidate(db, s);
    }
    let g = &s.gate;
    let rid = g.review.as_deref().ok_or(STALE)?;
    match outcome {
        review::Outcome::Failure(code, sent) => terminal(db, run, "failed", Some(code), sent),
        review::Outcome::Graph(graph) if run.leader => accept_graph(db, s, run, graph),
        review::Outcome::Verdict(v, receipt) if !run.leader => {
            if !super::native::owns_publication(db, s, &run.id)? {
                return terminal(db, run, "failed", Some("stale_state"), true);
            }
            let reviewer_dispatched = receipt.as_ref().is_none_or(super::check::Receipt::passed);
            if let Some(receipt) = receipt
                && run.follow_up.is_none()
            {
                // The primary logical run owns the check, including when an
                // unoffered physical attempt already ran it before recovery.
                db.execute(
                    "INSERT INTO verify_check_receipts VALUES(?,?)",
                    params![chat::root(run), serde_json::to_string(&receipt)?],
                )?;
            }
            if !reviewer_dispatched && matches!(&v, ReviewVerdict::Passed { .. }) {
                return terminal(db, run, "failed", Some("invalid_response"), false);
            }
            let Some(v) = chat::combine(run, v) else {
                return terminal(
                    db,
                    run,
                    "failed",
                    Some("reply_too_large"),
                    reviewer_dispatched,
                );
            };
            // A check failure from the approved baseline script remains an
            // immediate finding, not permission to contact a model. Otherwise
            // settle this leg and serialize the FIFO fence with publication.
            let state = match &v {
                ReviewVerdict::Passed { .. } => "passed",
                ReviewVerdict::Findings { .. } => "findings",
            };
            terminal(db, run, state, None, reviewer_dispatched)?;
            if reviewer_dispatched && let Some(ordinal) = chat::next(db, rid)? {
                let attempt = enqueue(db, rid, false, None, Some(s.reviewer()?))?;
                return chat::bind(db, &attempt, chat::root(run), ordinal, &v);
            }
            if db.execute(
                "UPDATE lifecycle_reviews SET verdict_json=? WHERE review_id=? AND build_id=?
                 AND round=? AND verdict_json IS NULL",
                params![serde_json::to_string(&v)?, rid, g.build, g.round],
            )? != 1
            {
                return Err(STALE);
            }
            match v {
                ReviewVerdict::Passed { .. } => g.change(db, "in_review", g.round, Some(rid), None),
                ReviewVerdict::Findings { .. } => {
                    let (start, budget, direction) = window(db, &g.build)?;
                    if g.round.checked_sub(start).is_none_or(|n| n >= budget) {
                        return g.change(db, "build", g.round, Some(rid), Some("verify_budget"));
                    }
                    g.change(db, "build", g.round, Some(rid), Some("verify_rework"))?;
                    enqueue(db, rid, true, direction.as_deref(), None)?;
                    Ok(())
                }
            }
        }
        _ => Err(DB),
    }
}

#[derive(Clone)]
pub(super) struct Intent {
    pub mission: String,
    pub request: RequestId,
    pub action: Action,
}

impl Intent {
    // None: replay; Some(None): record only; Some(Some(snapshot)): validate Git.
    pub fn preflight(&self, db: &Connection) -> Res<Option<Option<Snapshot>>> {
        let m = &self.mission;
        let previous: Option<String> = db
            .query_row(
                "SELECT payload FROM verify_requests WHERE mission_id=? AND request_id=?",
                params![m, self.request.request_id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(old) = previous {
            return if old == serde_json::to_string(&self.action)? {
                Ok(None)
            } else {
                Err(Fault("idempotency_conflict"))
            };
        }
        mission_exists(db, m)?;
        if let Some(rid) = self.action.review_id()
            && !db.query_row(
                "SELECT EXISTS(SELECT 1 FROM lifecycle_reviews JOIN build_authorizations USING(build_id)
                 WHERE mission_id=? AND review_id=?)",
                params![m, rid], |r| r.get::<_, bool>(0),
            )?
        {
            return Err(Fault("review_not_found"));
        }
        let snapshot = load(db, m)?;
        if matches!(self.action, Action::Resume) {
            return Ok(Some(snapshot.filter(|s| {
                s.run
                    .as_ref()
                    .is_some_and(|r| r.state == "interrupted" && s.owns(r))
            })));
        }
        let s = snapshot.ok_or(STALE)?;
        let g = &s.gate;
        if self.action.review_id() != g.review.as_deref()
            || matches!(
                g.blocker.as_deref(),
                Some("merge_active" | "merge_uncertain")
            )
        {
            return Err(STALE);
        }
        let run = s.run.as_ref().ok_or(STALE)?;
        let allowed = match self.action {
            Action::Rework { .. } => {
                !g.parked
                    && ((g.phase == "in_review"
                        && g.blocker.is_none()
                        && matches!(s.verdict, Some(ReviewVerdict::Passed { .. })))
                        || (g.phase == "build"
                            && !s.findings().is_empty()
                            && (matches!(
                                g.blocker.as_deref(),
                                Some(
                                    "verify_budget"
                                        | "verify_no_progress"
                                        | "verify_invalid_graph"
                                        | "verify_stale"
                                )
                            ) || (s.owns(run) && run.state == "failed"))))
            }
            Action::Retry { .. } => {
                s.owns(run) && matches!(run.state.as_str(), "failed" | "interrupted")
            }
            Action::Resume => false,
        };
        if !allowed {
            return Err(STALE);
        }
        Ok(Some(Some(s)))
    }

    // Outer error rolls back. A stale input on an interrupted review instead
    // commits the move to Build, then reports conflict to an explicit retry.
    pub fn apply(
        &self,
        db: &Connection,
        before: Option<Snapshot>,
        unchanged: bool,
    ) -> Res<Res<bool>> {
        let Some(current) = self.preflight(db)? else {
            return Ok(Ok(false));
        };
        if current != before {
            return Err(STALE);
        }
        if let Some(s) = before {
            let g = &s.gate;
            let rid = g.review.as_deref().ok_or(STALE)?;
            let run = s.run.as_ref().ok_or(STALE)?;
            if !unchanged {
                if matches!(self.action, Action::Rework { .. }) {
                    return Err(STALE);
                }
                invalidate(db, &s)?;
                if !matches!(self.action, Action::Resume) {
                    return Ok(Err(STALE));
                }
            } else if let Action::Rework { direction, .. } = &self.action {
                db.execute(
                    "INSERT INTO verify_windows VALUES(?,?,3,?,?) ON CONFLICT(build_id) DO UPDATE SET
                     start_round=excluded.start_round,direction=excluded.direction,request_id=excluded.request_id",
                    params![g.build, g.round, direction, self.request.request_id],
                )?;
                g.change(db, "build", g.round, Some(rid), Some("verify_rework"))?;
                enqueue(db, rid, true, Some(direction), None)?;
            } else {
                // Retry and Resume All continue this review, never a new
                // preference. Pre-upgrade runs used the frozen Leader.
                let reviewer = if run.leader {
                    None
                } else {
                    Some(
                        run.reviewer
                            .as_ref()
                            .unwrap_or(&s.ledger.as_ref().ok_or(STALE)?.leader),
                    )
                };
                let attempt = enqueue(db, rid, run.leader, run.direction.as_deref(), reviewer)?;
                if let Some(check) = &run.follow_up {
                    chat::bind(db, &attempt, &check.root, check.ordinal, &check.prior)?;
                }
            }
        }
        db.execute(
            "INSERT INTO verify_requests VALUES(?,?,?)",
            params![
                self.mission,
                self.request.request_id,
                serde_json::to_string(&self.action)?
            ],
        )?;
        Ok(Ok(true))
    }
}

pub(super) fn mission_exists(db: &Connection, m: &str) -> Res<()> {
    if !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM mission_approvals WHERE mission_id=?)",
        [m],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(Fault("mission_not_found"));
    }
    Ok(())
}

pub(super) fn view(db: &Connection, m: &str) -> Res<Value> {
    mission_exists(db, m)?;
    let mut out = json!({
        "review":null, "run_id":null, "state":"waiting", "verdict":null,
        "partial_text":"", "error_code":null, "blocking_project_id":null
    });
    let mut q = db.prepare(
        "SELECT v.input_json,v.verdict_json,r.state,r.partial_text,r.error_code,w.error_code,
                w.project_id,s.blocker,s.review_id,v.review_id,l.error_code,c.receipt_json,
                coalesce(a.root_run_id,n.root_run_id,r.run_id)
         FROM build_authorizations b JOIN lifecycle_state s USING(build_id)
         LEFT JOIN verify_waiting w USING(build_id)
         LEFT JOIN lifecycle_reviews v ON v.build_id=b.build_id
         LEFT JOIN verify_runs r ON r.review_id=v.review_id AND r.kind='review'
         LEFT JOIN verify_chat_attempts a ON a.run_id=r.run_id
         LEFT JOIN verify_native_successors n ON n.successor=r.run_id
         LEFT JOIN verify_check_receipts c ON c.run_id=coalesce(a.root_run_id,n.root_run_id,r.run_id)
         LEFT JOIN verify_runs l ON l.seq=(SELECT max(seq) FROM verify_runs WHERE review_id=v.review_id)
         WHERE b.mission_id=? ORDER BY (v.review_id=s.review_id) DESC,r.seq DESC LIMIT 1",
    )?;
    let mut rows = q.query([m])?;
    if let Some(r) = rows.next()? {
        let mut error: Option<String> = r.get(5)?;
        out["blocking_project_id"] = json!(r.get::<_, Option<String>>(6)?);
        if let Some(state) = r.get::<_, Option<String>>(2)? {
            let input: ReviewInput = serde_json::from_str(&r.get::<_, String>(0)?)?;
            let result: Option<ReviewVerdict> = r
                .get::<_, Option<String>>(1)?
                .as_deref()
                .map(serde_json::from_str)
                .transpose()?;
            let active = r.get::<_, Option<String>>(8)? == r.get::<_, Option<String>>(9)?;
            let blocker: Option<String> = r.get(7)?;
            let text: String = r.get(3)?;
            let stale = !active && state == "passed";
            if stale {
                error = Some("stale_state".into());
            } else if active {
                error = blocker
                    .filter(|v| v.starts_with("verify_") && v != "verify_rework")
                    .or(r.get(10)?)
                    .or(r.get(4)?);
            } else {
                error = error.or(r.get(4)?);
            }
            out["review"] = json!(input);
            out["run_id"] = json!(r.get::<_, String>(12)?);
            out["state"] = json!(if stale { "failed" } else { &state });
            out["partial_text"] = json!(if review::safe(&text) {
                &text
            } else {
                "[redacted]"
            });
            // Keep earlier physical attempts inspectable without presenting
            // their partial text as part of the new verdict or seeding it.
            if let Some(rid) = r.get::<_, Option<String>>(9)? {
                let mut prior = db.prepare(
                    "SELECT v.run_id,v.partial_text,v.state,v.error_code,n.successor
                    FROM verify_native_successors n JOIN verify_runs v ON v.run_id=n.prior
                    WHERE v.review_id=? ORDER BY v.seq DESC LIMIT 8",
                )?;
                let history = prior.query_map([rid], |row| {
                    let text:String=row.get(1)?;
                    Ok(json!({"run_id":row.get::<_,String>(0)?, "state":row.get::<_,String>(2)?,
                        "error_code":row.get::<_,Option<String>>(3)?, "successor":row.get::<_,String>(4)?,
                        "partial_text":if review::safe(&text){text}else{"[redacted]".into()}}))
                })?.collect::<rusqlite::Result<Vec<_>>>()?;
                if !history.is_empty() {
                    out["prior_attempts"] = json!(history);
                }
            }
            if !stale {
                out["verdict"] = json!(result);
                if let Some(receipt) = r.get::<_, Option<String>>(11)? {
                    out["check_receipt"] = serde_json::from_str(&receipt)?;
                }
            }
        }
        out["error_code"] = json!(error);
    }
    Ok(out)
}
