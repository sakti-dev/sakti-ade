//! SQLite authority. Evidence is produced between read and write snapshots.
//! Every writer compares the entire observed ledger, not just the last phase.
use reylo::sqlx::{self, Row as _, SqliteConnection};
use sakti_protocol::{AgentSelection, ProposalProject, SpecificationOrigin, SpecificationRevision};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Action, DB, Fault, Res, STALE, chat, git, id, review, uuid};
use crate::db;
use crate::{
    builds::git::{branch, oid},
    lifecycle_contract::{
        BuildKey, RequestId, ReviewFinding, ReviewInput, ReviewVerdict, SliceDeclaration,
    },
};

#[cfg(test)]
pub(crate) const SCHEMA: &str = include_str!("../../../tests/fixtures/schema/verify.sql");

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
    async fn change_sqlx(
        &self,
        db: &mut SqliteConnection,
        phase: &str,
        round: u32,
        review: Option<&str>,
        blocker: Option<&str>,
    ) -> Res<()> {
        let change = sqlx::query(
            "UPDATE lifecycle_state SET phase=?,round=?,review_id=?,blocker=?,version=version+1
             WHERE build_id=? AND phase=? AND round=? AND version=? AND review_id IS ?
               AND blocker IS ? AND resume_required=? AND version<9223372036854775807",
        )
        .bind(phase)
        .bind(round)
        .bind(review)
        .bind(blocker)
        .bind(&self.build)
        .bind(&self.phase)
        .bind(self.round)
        .bind(self.version)
        .bind(self.review.as_deref())
        .bind(self.blocker.as_deref())
        .bind(self.parked)
        .execute(&mut *db)
        .await?;
        if change.rows_affected() != 1 {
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
    pub(super) proof: Option<(ReviewInput, ReviewVerdict, String)>,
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

async fn adjustment_pending_sqlx(db: &mut SqliteConnection, build: &str) -> Res<bool> {
    let installed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema
         WHERE type='table' AND name='leader_adjustments')",
    )
    .fetch_one(&mut *db)
    .await?;
    if !installed {
        return Ok(false);
    }
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM leader_adjustments WHERE build_id=? AND state!='applied')",
    )
    .bind(build)
    .fetch_one(&mut *db)
    .await?)
}

async fn retired_ids_sqlx(
    db: &mut SqliteConnection,
    build: &str,
) -> Res<std::collections::BTreeSet<String>> {
    let installed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='toolkit_slice_changes')",
    )
    .fetch_one(&mut *db)
    .await?;
    if !installed {
        return Ok(std::collections::BTreeSet::new());
    }
    let ids: Vec<String> =
        sqlx::query_scalar("SELECT slice_id FROM toolkit_slice_changes WHERE build_id=?")
            .bind(build)
            .fetch_all(&mut *db)
            .await?;
    Ok(ids.into_iter().collect())
}

async fn retired_settled_sqlx(
    db: &mut SqliteConnection,
    build: &str,
    slice: &crate::work_slices::store::Published,
) -> Res<Option<bool>> {
    let decl = slice.slice();
    let row: Option<(String, String, i64, Option<String>, bool)> = sqlx::query_as(
        "SELECT a.attempt_id,a.state,a.version,c.intent,c.safe
         FROM lifecycle_current_workers w
         JOIN lifecycle_worker_attempts a USING(attempt_id,build_id,slice_id,project_id)
         JOIN worker_control c USING(attempt_id)
         WHERE w.build_id=? AND w.slice_id=? AND w.project_id=?",
    )
    .bind(build)
    .bind(&decl.id)
    .bind(&decl.project_id)
    .fetch_optional(&mut *db)
    .await?;
    let (attempt, state, intent) = match row {
        Some((id, state, version, intent, _safe)) => {
            u64::try_from(version).map_err(|_| DB)?;
            if slice.attempt.as_ref().is_none_or(|a| a.attempt_id != id) {
                return Err(DB);
            }
            (Some(id), Some(state), intent)
        }
        None => (None, None, None),
    };
    let (integrated, integration, unreaped, uncertain): (bool, bool, bool, bool) = sqlx::query_as(
        "SELECT EXISTS(SELECT 1 FROM lifecycle_integrations
                       WHERE build_id=?1 AND slice_id=?2 AND project_id=?3),
                EXISTS(SELECT 1 FROM wi_operations
                       WHERE build_id=?1 AND slice_id=?2 AND project_id=?3
                         AND state IN ('checking','applying','recovering')),
                EXISTS(SELECT 1 FROM worker_runs r
                       JOIN lifecycle_worker_attempts a USING(attempt_id)
                       WHERE a.build_id=?1 AND a.slice_id=?2 AND a.project_id=?3 AND r.reaped=0),
                EXISTS(SELECT 1 FROM lifecycle_worker_attempts a
                      JOIN lifecycle_current_workers w USING(attempt_id,build_id,slice_id,project_id)
                      WHERE a.build_id=?1 AND a.slice_id=?2 AND a.project_id=?3
                        AND a.error_code IN ('reap_unconfirmed','dispatch_uncertain'))",
    )
    .bind(build)
    .bind(&decl.id)
    .bind(&decl.project_id)
    .fetch_one(&mut *db)
    .await?;
    let live = matches!(state.as_deref(), Some("starting" | "running" | "pausing"));
    let integration = integration || (state.as_deref() == Some("completed") && !integrated);
    let unsettled = live || unreaped || integration || uncertain;
    let terminal = matches!(
        state.as_deref(),
        None | Some("cancelled" | "failed" | "needs_attention")
    );
    Ok((slice.retired
        && slice.state != "preparing"
        && terminal
        && !integrated
        && !unsettled
        && intent.is_none())
    .then_some(attempt.is_some()))
}

async fn role_selection_sqlx(db: &mut SqliteConnection, role: &str) -> Res<Option<AgentSelection>> {
    let installed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='agent_role_preferences')",
    )
    .fetch_one(&mut *db)
    .await?;
    if !installed {
        return Ok(None);
    }
    let raw: Option<String> =
        sqlx::query_scalar("SELECT selection_json FROM agent_role_preferences WHERE role = ?")
            .bind(role)
            .fetch_optional(&mut *db)
            .await?;
    Ok(raw.as_deref().map(serde_json::from_str).transpose()?)
}

async fn ledger_sqlx(db: &mut SqliteConnection, m: &str, g: &Gate) -> Res<Option<Ledger>> {
    let b = &g.build;
    if adjustment_pending_sqlx(&mut *db, b).await? {
        return Ok(None);
    }
    type LedgerRow = (
        u32,
        String,
        String,
        String,
        Option<String>,
        String,
        String,
        i64,
    );
    let row: Option<LedgerRow> =
        sqlx::query_as(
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
        )
        .bind(m)
        .bind(b)
        .fetch_optional(&mut *db)
        .await?;
    let Some((revision, frozen, selection, origin, source, content, graph, count)) = row else {
        return Ok(None);
    };
    let count = usize::try_from(count).map_err(|_| DB)?;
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
    let rows = sqlx::query(
        "SELECT t.project_id,t.base_branch,t.base_commit,t.branch,t.location,t.directory_id,
                t.path,a.project_json,x.review_id,x.target_branch,
                x.reviewed_mission_commit,x.merged_commit,v.input_json,v.verdict_json
         FROM build_members t JOIN mission_members a ON a.mission_id=? AND a.project_id=t.project_id
         LEFT JOIN lifecycle_merged_projects x USING(build_id,project_id)
         LEFT JOIN lifecycle_reviews v ON v.review_id=x.review_id AND v.build_id=t.build_id
         WHERE t.build_id=? ORDER BY t.project_id",
    )
    .bind(m)
    .bind(b)
    .fetch_all(&mut *db)
    .await?;
    let key = BuildKey {
        mission_id: m.into(),
        build_id: b.clone(),
        spec_revision: revision,
    };
    for r in rows {
        let mut member = Member {
            id: r.try_get(0)?,
            target: r.try_get(1)?,
            base: r.try_get(2)?,
            branch: r.try_get(3)?,
            location: r.try_get(4)?,
            directory: r.try_get(5)?,
            path: r.try_get(6)?,
            head: r.try_get(2)?,
            merged: r.try_get(11)?,
            proof: None,
        };
        let project: ProposalProject = serde_json::from_str(&r.try_get::<String, _>(7)?)?;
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
            let rid: String = r.try_get(8)?;
            let input: ReviewInput = serde_json::from_str(&r.try_get::<String, _>(12)?)?;
            let verdict: ReviewVerdict = serde_json::from_str(&r.try_get::<String, _>(13)?)?;
            let reviewed: String = r.try_get(10)?;
            if !id(&rid)
                || !oid(merged)
                || input.review_id != rid
                || input.build != key
                || input.round > g.round
                || member.target != r.try_get::<String, _>(9)?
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

    use crate::work_slices::store as slices;
    let retired = retired_ids_sqlx(&mut *db, b).await?;
    let mut retired_current = 0;
    let mut accepted = Vec::new();
    if !retired.is_empty() {
        let slices::Lookup::Found(projected) = slices::lookup_sqlx(&mut *db, m).await? else {
            return Ok(None);
        };
        if projected.build_id != *b || projected.graph_state != "ready" {
            return Ok(None);
        }
        let mut accounted = 0;
        for item in &projected.slices {
            if item.retired {
                let Some(current) = retired_settled_sqlx(&mut *db, b, item).await? else {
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
        let unsettled: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM slice_attempts WHERE build_id=? AND state!='prepared')",
        )
        .bind(b)
        .fetch_one(&mut *db)
        .await?;
        if unsettled {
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
        let rework: Vec<(u32, String)> = sqlx::query_as(
            "SELECT round,graph_json FROM lifecycle_rework WHERE build_id=? ORDER BY round",
        )
        .bind(b)
        .fetch_all(&mut *db)
        .await?;
        let mut round = 1u32;
        for (row_round, graph_json) in rework {
            round = round.checked_add(1).ok_or(DB)?;
            let Some(extra) = review::parse(&graph_json) else {
                return Ok(None);
            };
            if round != row_round || !review::extend(&mut accepted, extra, &members, false) {
                return Ok(None);
            }
        }
        if round != g.round {
            return Ok(None);
        }
    }

    // Integration appends immutable receipts in commit order. A joined completion
    // must belong to the current winner; no guessed success from a Git tip.
    let receipt_rows: Vec<(String, String, String, String, String, String, String)> =
        sqlx::query_as(
            "SELECT i.slice_id,i.project_id,i.attempt_id,w.base_commit,c.result_commit,
                    i.previous_mission_commit,i.mission_commit
             FROM lifecycle_integrations i
             JOIN lifecycle_current_workers u USING(build_id,slice_id,project_id,attempt_id)
             JOIN lifecycle_worker_attempts w USING(build_id,slice_id,project_id,attempt_id)
             JOIN lifecycle_completed_attempts c USING(attempt_id)
             WHERE i.build_id=? AND w.state='completed' ORDER BY i.rowid",
        )
        .bind(b)
        .fetch_all(&mut *db)
        .await?;
    let receipts: Vec<Receipt> = receipt_rows
        .into_iter()
        .map(
            |(slice, project, attempt, base, result, before, after)| Receipt {
                slice,
                project,
                attempt,
                base,
                result,
                before,
                after,
            },
        )
        .collect();
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM lifecycle_current_workers WHERE build_id=?),
                (SELECT count(*) FROM lifecycle_integrations WHERE build_id=?)",
    )
    .bind(b)
    .bind(b)
    .fetch_one(&mut *db)
    .await?;
    let counts = (
        usize::try_from(counts.0).map_err(|_| DB)?,
        usize::try_from(counts.1).map_err(|_| DB)?,
    );
    if receipts.len() != accepted.len()
        || counts != (accepted.len() + retired_current, accepted.len())
    {
        return Ok(None);
    }
    if let Some(builder) = receipts.iter().find(|r| r.slice == "builder") {
        let sequential: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM orchestration_approvals a
             JOIN build_authorizations b USING(mission_id,revision)
             WHERE b.build_id=? AND a.mode='seq')",
        )
        .bind(b)
        .fetch_one(&mut *db)
        .await?;
        if sequential {
            let primary = members
                .iter_mut()
                .find(|m| m.id == builder.project)
                .ok_or(DB)?;
            let direct: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM lifecycle_worker_attempts WHERE attempt_id=? AND branch=? AND path=?)",
            )
            .bind(&builder.attempt).bind(&primary.branch).bind(&primary.path)
            .fetch_one(&mut *db).await?;
            if direct {
                primary.head = crate::builds::freeze::prepared_project_commit(
                    &mut *db,
                    b,
                    &primary.id,
                    &primary.base,
                )
                .await?;
            }
            if members.len() > 1 && !apply_builder_heads(&mut *db, &mut members, builder).await? {
                return Ok(None);
            }
        }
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
                        || p.merge_candidate
                            .as_deref()
                            .is_some_and(|candidate| !oid(candidate))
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

// The seed heads for companion Projects come only from the successful Builder
// operation. Later repair integrations chain from those exact commits.
async fn apply_builder_heads(
    db: &mut SqliteConnection,
    members: &mut [Member],
    builder: &Receipt,
) -> Res<bool> {
    let receipt: Option<Option<String>> = sqlx::query_scalar(
        "SELECT json_extract(f.report,'$.sequential_project_commits')
         FROM worker_runs r JOIN toolkit_worker_reports f USING(operation_id,attempt_id)
         WHERE r.attempt_id=? AND r.reaped=1 AND r.dispatch='dispatched' AND r.error_code IS NULL
         ORDER BY r.generation DESC LIMIT 1",
    )
    .bind(&builder.attempt)
    .fetch_optional(db)
    .await?;
    let Some(Some(raw)) = receipt else {
        return Ok(false);
    };
    let mut heads: std::collections::BTreeMap<String, String> = serde_json::from_str(&raw)?;
    if heads.len() + 1 != members.len() {
        return Ok(false);
    }
    for member in members.iter_mut().filter(|m| m.id != builder.project) {
        let Some(commit) = heads.remove(&member.id) else {
            return Ok(false);
        };
        if !oid(&commit) || commit.len() != member.base.len() {
            return Ok(false);
        }
        member.head = commit;
    }
    Ok(heads.is_empty())
}

#[cfg(test)]
mod sequential_receipt_tests {
    use super::*;
    use reylo::sqlx::Connection as _;

    fn member(id: &str) -> Member {
        Member {
            id: id.into(),
            target: String::new(),
            base: "a".repeat(40),
            branch: String::new(),
            location: String::new(),
            directory: String::new(),
            path: String::new(),
            head: "a".repeat(40),
            merged: None,
            proof: None,
        }
    }

    #[tokio::test]
    async fn sequential_receipt_requires_every_companion_from_a_successful_completion() {
        let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
        sqlx::raw_sql(
            "CREATE TABLE worker_runs(operation_id TEXT,attempt_id TEXT,generation INTEGER,
                 reaped INTEGER,dispatch TEXT,error_code TEXT);
             CREATE TABLE toolkit_worker_reports(operation_id TEXT,attempt_id TEXT,report TEXT);
             INSERT INTO worker_runs VALUES
                 ('prior','builder-attempt',1,1,'dispatched','runtime_error'),
                 ('completion','builder-attempt',2,1,'dispatched',NULL),
                 ('follow-up','builder-attempt',3,1,'dispatched',NULL);",
        )
        .execute(&mut db)
        .await
        .unwrap();
        let builder = Receipt {
            slice: "builder".into(),
            project: "api".into(),
            attempt: "builder-attempt".into(),
            base: String::new(),
            result: String::new(),
            before: String::new(),
            after: String::new(),
        };
        let mut members = [member("api"), member("desktop"), member("docs")];
        let commit = "b".repeat(40);
        let complete = json!({"sequential_project_commits":{"desktop":commit,"docs":commit}});
        sqlx::query("INSERT INTO toolkit_worker_reports VALUES('prior','builder-attempt',?)")
            .bind(complete.to_string())
            .execute(&mut db)
            .await
            .unwrap();
        assert!(
            !apply_builder_heads(&mut db, &mut members, &builder)
                .await
                .unwrap()
        );
        sqlx::query("INSERT INTO toolkit_worker_reports VALUES('completion','builder-attempt',?)")
            .bind(json!({"sequential_project_commits":{"desktop":commit}}).to_string())
            .execute(&mut db)
            .await
            .unwrap();
        assert!(
            !apply_builder_heads(&mut db, &mut members, &builder)
                .await
                .unwrap()
        );
        sqlx::query("UPDATE toolkit_worker_reports SET report=? WHERE operation_id='completion'")
            .bind(complete.to_string())
            .execute(&mut db)
            .await
            .unwrap();
        assert!(
            apply_builder_heads(&mut db, &mut members, &builder)
                .await
                .unwrap()
        );
        assert_eq!(members[0].head, "a".repeat(40));
        assert_eq!(members[1].head, commit);
        assert_eq!(members[2].head, commit);
    }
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

    pub(super) async fn check_sqlx(&self, db: &mut SqliteConnection) -> Res<()> {
        if load_sqlx(db, &self.mission).await?.as_ref() != Some(self) {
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

pub(super) async fn load_sqlx(db: &mut SqliteConnection, mission: &str) -> Res<Option<Snapshot>> {
    type GateRow = (
        String,
        String,
        u32,
        i64,
        Option<String>,
        bool,
        Option<String>,
    );
    let gate_row: Option<GateRow> = sqlx::query_as(
        "SELECT s.build_id,s.phase,s.round,s.version,s.review_id,s.resume_required,s.blocker
         FROM lifecycle_state s JOIN build_authorizations b USING(build_id) WHERE b.mission_id=?",
    )
    .bind(mission)
    .fetch_optional(&mut *db)
    .await?;
    let Some((build, phase, round, version, review, parked, blocker)) = gate_row else {
        return Ok(None);
    };
    let gate = Gate {
        build,
        phase,
        round,
        version,
        review,
        parked,
        blocker,
    };
    let ledger = ledger_sqlx(&mut *db, mission, &gate).await?;
    let (mut input, mut verdict, mut seal, mut run) = (None, None, None, None);
    if let Some(rid) = &gate.review {
        let (raw, result, digest): (String, Option<String>, Option<String>) = sqlx::query_as(
            "SELECT input_json,verdict_json,seal FROM lifecycle_reviews
             LEFT JOIN verify_inputs USING(review_id) WHERE review_id=? AND build_id=? AND round=?",
        )
        .bind(rid)
        .bind(&gate.build)
        .bind(gate.round)
        .fetch_one(&mut *db)
        .await?;
        input = Some(serde_json::from_str(&raw)?);
        verdict = result.as_deref().map(serde_json::from_str).transpose()?;
        seal = digest;
        let run_row: Option<(String, bool, String, Option<String>)> = sqlx::query_as(
            "SELECT run_id,kind='leader',state,direction FROM verify_runs
             WHERE review_id=? ORDER BY seq DESC LIMIT 1",
        )
        .bind(rid)
        .fetch_optional(&mut *db)
        .await?;
        run = run_row.map(|(id, leader, state, direction)| Run {
            id,
            leader,
            state,
            direction,
            reviewer: None,
            follow_up: None,
            logical_root: None,
        });
        if let Some(run) = &mut run
            && !run.leader
            && reviewer_schema_sqlx(&mut *db).await?
        {
            let binding: Option<String> = sqlx::query_scalar(
                "SELECT selection_json FROM verify_reviewer_bindings WHERE run_id=?",
            )
            .bind(&run.id)
            .fetch_optional(&mut *db)
            .await?;
            run.reviewer = binding.as_deref().map(serde_json::from_str).transpose()?;
        }
    }
    if let Some(run) = run.as_mut().filter(|r| !r.leader) {
        run.logical_root = sqlx::query_scalar(
            "SELECT root_run_id FROM verify_native_successors WHERE successor=?",
        )
        .bind(&run.id)
        .fetch_optional(&mut *db)
        .await?;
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
        let assigned = chat::assigned_sqlx(&mut *db, &snapshot).await?;
        snapshot.run.as_mut().ok_or(DB)?.follow_up = assigned;
    }
    Ok(Some(snapshot))
}

pub(super) async fn pending_sqlx(db: &mut SqliteConnection) -> Res<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT b.mission_id FROM lifecycle_state s JOIN build_authorizations b USING(build_id)
         WHERE s.resume_required=0 AND
         ((s.phase='build' AND s.blocker IS NULL AND s.review_id IS NULL) OR
          (s.phase IN ('build','verify') AND EXISTS
            (SELECT 1 FROM verify_runs WHERE review_id=s.review_id AND state='queued')))
         ORDER BY b.rowid",
    )
    .fetch_all(&mut *db)
    .await?)
}

async fn reviewer_schema_sqlx(db: &mut SqliteConnection) -> Res<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='verify_reviewer_bindings')",
    )
    .fetch_one(&mut *db)
    .await?)
}

async fn approved_reviewer_sqlx(
    db: &mut SqliteConnection,
    build: &str,
) -> Res<Option<AgentSelection>> {
    use sakti_protocol::{OrchestrationMode, OrchestrationStep, OrchestrationSubmission};
    if cfg!(test)
        && !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='orchestration_approvals')",
        )
        .fetch_one(&mut *db)
        .await?
    {
        return Ok(None);
    }
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT a.mode,s.payload FROM build_authorizations b
         JOIN orchestration_approvals a ON a.mission_id=b.mission_id AND a.revision=b.revision
         JOIN orchestration_submissions s USING(mission_id,submission_id,revision)
         WHERE b.build_id=?",
    )
    .bind(build)
    .fetch_optional(db)
    .await?;
    let Some((mode, payload)) = row else {
        return Ok(None);
    };
    let mode = match mode.as_str() {
        "seq" => OrchestrationMode::Seq,
        "dag" => OrchestrationMode::Dag,
        "max" => OrchestrationMode::Max,
        _ => return Err(DB),
    };
    let submission: OrchestrationSubmission = serde_json::from_str(&payload)?;
    let configuration = submission
        .modes
        .steps(mode)
        .iter()
        .find_map(|step| match step {
            OrchestrationStep::Verify { agent, .. } => Some(agent.clone()),
            _ => None,
        })
        .ok_or(DB)?;
    Ok(Some(AgentSelection {
        profile_id: None,
        configuration,
    }))
}

pub(super) async fn enqueue_sqlx(
    db: &mut SqliteConnection,
    rid: &str,
    leader: bool,
    direction: Option<&str>,
    reviewer: Option<&AgentSelection>,
) -> Res<String> {
    let run = uuid();
    sqlx::query(
        "INSERT INTO verify_runs(run_id,review_id,kind,direction,state) VALUES(?,?,?,?,'queued')",
    )
    .bind(&run)
    .bind(rid)
    .bind(if leader { "leader" } else { "review" })
    .bind(direction)
    .execute(&mut *db)
    .await?;
    if let Some(selection) = reviewer
        && !leader
        && reviewer_schema_sqlx(&mut *db).await?
    {
        sqlx::query("INSERT INTO verify_reviewer_bindings(run_id,selection_json) VALUES(?,?)")
            .bind(&run)
            .bind(serde_json::to_string(selection)?)
            .execute(&mut *db)
            .await?;
    }
    Ok(run)
}

pub(super) async fn queue_sqlx(
    db: &mut SqliteConnection,
    s: &Snapshot,
    pins: Result<git::Pins, git::Blocked>,
) -> Res<()> {
    s.check_sqlx(&mut *db).await?;
    let g = &s.gate;
    if !s.ready() {
        return Err(STALE);
    }
    let mut p = match pins {
        Err(e) => {
            sqlx::query(
                "INSERT INTO verify_waiting VALUES(?,?,?) ON CONFLICT(build_id) DO UPDATE SET
                 error_code=excluded.error_code,project_id=excluded.project_id",
            )
            .bind(&g.build)
            .bind(e.code)
            .bind(&e.project)
            .execute(&mut *db)
            .await?;
            return Ok(());
        }
        Ok(p) => p,
    };
    sqlx::query("DELETE FROM verify_waiting WHERE build_id=?")
        .bind(&g.build)
        .execute(&mut *db)
        .await?;
    let prior: Option<String> = sqlx::query_scalar(
        "SELECT review_id FROM lifecycle_reviews JOIN verify_inputs USING(review_id)
         WHERE build_id=? AND round=? AND seal=? AND verdict_json IS NULL ORDER BY lifecycle_reviews.rowid DESC LIMIT 1",
    )
    .bind(&g.build)
    .bind(g.round)
    .bind(&p.seal)
    .fetch_optional(&mut *db)
    .await?;
    let restored = prior.is_some();
    if let Some(review_id) = prior {
        p.input.review_id = review_id;
    } else {
        sqlx::query("INSERT INTO lifecycle_reviews VALUES(?,?,?,?,NULL)")
            .bind(&p.input.review_id)
            .bind(&g.build)
            .bind(g.round)
            .bind(serde_json::to_string(&p.input)?)
            .execute(&mut *db)
            .await?;
        sqlx::query("INSERT INTO verify_inputs VALUES(?,?)")
            .bind(&p.input.review_id)
            .bind(&p.seal)
            .execute(&mut *db)
            .await?;
    }
    g.change_sqlx(&mut *db, "verify", g.round, Some(&p.input.review_id), None)
        .await?;
    // If invalidation temporarily hid this very seal, re-expose the failed
    // attempt. Only explicit Retry may authorize its unresolved questions.
    // A temporarily missing ledger/dirty worktree must not convert an old
    // ambiguous offer into a new automatic attempt when the same pins return.
    let prior_failed = restored
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM verify_runs WHERE review_id=? AND kind='review' AND state IN ('failed','interrupted'))",
        )
        .bind(&p.input.review_id)
        .fetch_one(&mut *db)
        .await?;
    if prior_failed
        || chat::next_sqlx(&mut *db, &p.input.review_id)
            .await?
            .is_some()
    {
        return Ok(());
    }
    let ledger = s.ledger.as_ref().ok_or(STALE)?;
    let selected = match approved_reviewer_sqlx(&mut *db, &g.build).await? {
        Some(selection) => Some(selection),
        None => role_selection_sqlx(&mut *db, "verify").await?,
    };
    enqueue_sqlx(
        &mut *db,
        &p.input.review_id,
        false,
        None,
        Some(selected.as_ref().unwrap_or(&ledger.leader)),
    )
    .await?;
    Ok(())
}

pub(super) async fn claim_sqlx(db: &mut SqliteConnection, s: &Snapshot) -> Res<()> {
    s.check_sqlx(&mut *db).await?;
    let run = s.run.as_ref().ok_or(STALE)?;
    if !s.queued() {
        return Err(STALE);
    }
    let change =
        sqlx::query("UPDATE verify_runs SET state='running' WHERE run_id=? AND state='queued'")
            .bind(&run.id)
            .execute(&mut *db)
            .await?;
    if change.rows_affected() != 1 {
        return Err(STALE);
    }
    Ok(())
}

pub(super) async fn append(root: &std::path::Path, run: &str, delta: &str) -> Res<()> {
    let file = root.join("host.sqlite3");
    let (run, delta) = (run.to_owned(), delta.to_owned());
    tokio::spawn(async move {
        db::write_sqlite_with(&file, db::Policy::Delivery, async |db| {
            let change = reylo::sqlx::query(
                "UPDATE verify_runs SET partial_text=partial_text||? WHERE run_id=? AND state='running'",
            )
            .bind(&delta)
            .bind(&run)
            .execute(db)
            .await?;
            if change.rows_affected() != 1 {
                return Err(STALE);
            }
            Ok(())
        }).await
    }).await.map_err(|_| DB)?
}

async fn terminal_sqlx(
    db: &mut SqliteConnection,
    run: &Run,
    state: &str,
    code: Option<&str>,
    sent: bool,
) -> Res<()> {
    let change = sqlx::query(
        "UPDATE verify_runs SET state=?,error_code=?,dispatch=? WHERE run_id=? AND state=?",
    )
    .bind(state)
    .bind(code)
    .bind(if sent { "dispatched" } else { "not_dispatched" })
    .bind(&run.id)
    .bind(&run.state)
    .execute(&mut *db)
    .await?;
    if change.rows_affected() != 1 {
        return Err(STALE);
    }
    Ok(())
}

pub(super) async fn invalidate_sqlx(db: &mut SqliteConnection, s: &Snapshot) -> Res<()> {
    let run = s.run.as_ref().ok_or(STALE)?;
    let now = load_sqlx(&mut *db, &s.mission).await?.ok_or(STALE)?;
    if now.gate != s.gate || now.run != s.run || !s.owns(run) {
        return Err(STALE);
    }
    if matches!(run.state.as_str(), "queued" | "running") {
        terminal_sqlx(
            &mut *db,
            run,
            "failed",
            Some("stale_state"),
            run.state == "running",
        )
        .await?;
    }
    // A stale Leader cannot authorize a new graph or silently drop findings.
    if run.leader {
        s.gate
            .change_sqlx(
                &mut *db,
                "build",
                s.gate.round,
                s.gate.review.as_deref(),
                Some("verify_stale"),
            )
            .await
    } else {
        s.gate
            .change_sqlx(&mut *db, "build", s.gate.round, None, None)
            .await
    }
}

async fn window_sqlx(db: &mut SqliteConnection, build: &str) -> Res<(u32, u32, Option<String>)> {
    Ok(sqlx::query_as(
        "SELECT start_round,allowance,direction FROM verify_windows WHERE build_id=?",
    )
    .bind(build)
    .fetch_optional(&mut *db)
    .await?
    .unwrap_or((1, 3, None)))
}

fn normalize(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

async fn finding_signature_sqlx(db: &mut SqliteConnection, s: &Snapshot) -> Res<Option<String>> {
    if let Some(review_id) = &s.gate.review {
        let receipt: Option<String> = sqlx::query_scalar(
            "SELECT c.receipt_json FROM verify_check_receipts c JOIN verify_runs r USING(run_id)
             WHERE r.review_id=? AND r.kind='review' AND r.state='findings'
               AND r.dispatch='not_dispatched' ORDER BY r.seq DESC LIMIT 1",
        )
        .bind(review_id)
        .fetch_optional(&mut *db)
        .await?;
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

async fn prior_objectives_sqlx(
    db: &mut SqliteConnection,
    s: &Snapshot,
    start: u32,
    signature: &str,
) -> Res<Objectives> {
    let mut prior = Objectives::new();
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT objectives FROM verify_rounds WHERE build_id=? AND round>? AND findings=?",
    )
    .bind(&s.gate.build)
    .bind(start)
    .bind(signature)
    .fetch_all(&mut *db)
    .await?;
    for raw in rows {
        prior.extend(serde_json::from_str::<Objectives>(&raw)?);
    }
    Ok(prior)
}

pub(super) async fn repair_history_sqlx(
    db: &mut SqliteConnection,
    s: &Snapshot,
) -> Res<Vec<(String, String)>> {
    let Some(signature) = finding_signature_sqlx(&mut *db, s).await? else {
        return Ok(Vec::new());
    };
    let start = window_sqlx(&mut *db, &s.gate.build).await?.0;
    let mut remaining = 4096usize;
    let mut history = Vec::new();
    for objective in prior_objectives_sqlx(db, s, start, &signature).await? {
        let cost = serde_json::to_vec(&objective)?.len() + 1;
        let Some(next) = remaining.checked_sub(cost) else {
            break;
        };
        remaining = next;
        history.push(objective);
    }
    Ok(history)
}

async fn reject_graph_sqlx(
    db: &mut SqliteConnection,
    g: &Gate,
    run: &Run,
    reason: &str,
) -> Res<()> {
    terminal_sqlx(&mut *db, run, "failed", Some(reason), true).await?;
    g.change_sqlx(
        &mut *db,
        "build",
        g.round,
        g.review.as_deref(),
        Some(reason),
    )
    .await
}

async fn accept_graph_sqlx(
    db: &mut SqliteConnection,
    s: &Snapshot,
    run: &Run,
    graph: Vec<SliceDeclaration>,
) -> Res<()> {
    let l = s.ledger.as_ref().ok_or(STALE)?;
    let g = &s.gate;
    let (start, budget, _) = window_sqlx(&mut *db, &g.build).await?;
    if g.round.checked_sub(start).is_none_or(|n| n >= budget) {
        return reject_graph_sqlx(&mut *db, g, run, "verify_budget").await;
    }
    let retired = retired_ids_sqlx(&mut *db, &g.build).await?;
    // An accepted node is already integrated. Reusing its Worker would need a
    // new candidate, so refuse the reuse instead of silently rewriting or
    // duplicating a node: the Leader appends a new in-scope node instead.
    if graph.iter().any(|d| l.graph.iter().any(|s| s.id == d.id)) {
        return reject_graph_sqlx(&mut *db, g, run, "verify_worker_integrated").await;
    }
    let mut all = l.graph.clone();
    if graph.iter().any(|d| retired.contains(&d.id))
        || !review::extend(&mut all, graph.clone(), &l.members, true)
    {
        return reject_graph_sqlx(&mut *db, g, run, "verify_invalid_graph").await;
    }
    let signature = finding_signature_sqlx(&mut *db, s).await?;
    let objectives: std::collections::BTreeSet<_> = graph
        .iter()
        .map(|d| (d.project_id.clone(), normalize(&d.objective)))
        .collect();
    if let Some(signature) = &signature
        && objectives.is_subset(&prior_objectives_sqlx(&mut *db, s, start, signature).await?)
    {
        return reject_graph_sqlx(&mut *db, g, run, "verify_no_progress").await;
    }
    let next = g.round.checked_add(1).ok_or(DB)?;
    sqlx::query("INSERT INTO lifecycle_rework VALUES(?,?,?)")
        .bind(&g.build)
        .bind(next)
        .bind(serde_json::to_string(&graph)?)
        .execute(&mut *db)
        .await?;
    sqlx::query("INSERT INTO verify_rounds VALUES(?,?,?,?,?)")
        .bind(&g.build)
        .bind(next)
        .bind(&run.id)
        .bind(signature.as_deref().unwrap_or("[]"))
        .bind(serde_json::to_string(&objectives)?)
        .execute(&mut *db)
        .await?;
    terminal_sqlx(&mut *db, run, "accepted", None, true).await?;
    g.change_sqlx(&mut *db, "build", next, None, None).await
}

/// The Leader reports that the exact recorded evidence cannot resolve the
/// finding. Record a distinct blocker so a person can supply what is missing:
/// no graph, round, repair budget, candidate or Worktree changes.
async fn accept_evidence_sqlx(
    db: &mut SqliteConnection,
    s: &Snapshot,
    run: &Run,
    summary: &str,
) -> Res<()> {
    if !review::valid_evidence(summary) {
        return terminal_sqlx(&mut *db, run, "failed", Some("invalid_response"), true).await;
    }
    let g = &s.gate;
    terminal_sqlx(&mut *db, run, "failed", Some("evidence_required"), true).await?;
    g.change_sqlx(
        &mut *db,
        "build",
        g.round,
        g.review.as_deref(),
        Some("verify_evidence_required"),
    )
    .await
}

pub(super) async fn finish_sqlx(
    db: &mut SqliteConnection,
    s: &Snapshot,
    outcome: review::Outcome,
    current: bool,
    shutdown: bool,
) -> Res<()> {
    let run = s.run.as_ref().ok_or(DB)?;
    let now = load_sqlx(&mut *db, &s.mission).await?.ok_or(STALE)?;
    if run.state != "running" || !s.owns(run) {
        return Err(STALE);
    }
    if now.run != s.run {
        // Release only our own still-running journal entry. The replacement
        // gate, claim and verdict belong to a different invocation.
        return terminal_sqlx(&mut *db, run, "interrupted", Some("stale_state"), true).await;
    }
    if shutdown || now.gate != s.gate {
        return terminal_sqlx(&mut *db, run, "interrupted", Some("host_interrupted"), true).await;
    }
    if !current || &now != s {
        return invalidate_sqlx(&mut *db, s).await;
    }
    let g = &s.gate;
    let rid = g.review.as_deref().ok_or(STALE)?;
    match outcome {
        review::Outcome::Failure(code, sent) => {
            terminal_sqlx(&mut *db, run, "failed", Some(code), sent).await
        }
        review::Outcome::Graph(graph) if run.leader => {
            accept_graph_sqlx(&mut *db, s, run, graph).await
        }
        review::Outcome::Evidence(summary) if run.leader => {
            accept_evidence_sqlx(&mut *db, s, run, &summary).await
        }
        review::Outcome::Verdict(v, receipt) if !run.leader => {
            if !super::native::owns_publication_sqlx(&mut *db, s, &run.id).await? {
                return terminal_sqlx(&mut *db, run, "failed", Some("stale_state"), true).await;
            }
            let reviewer_dispatched = receipt.as_ref().is_none_or(super::check::Receipt::passed);
            if let Some(receipt) = receipt
                && run.follow_up.is_none()
            {
                // The primary logical run owns the check, including when an
                // unoffered physical attempt already ran it before recovery.
                sqlx::query("INSERT INTO verify_check_receipts VALUES(?,?)")
                    .bind(chat::root(run))
                    .bind(serde_json::to_string(&receipt)?)
                    .execute(&mut *db)
                    .await?;
            }
            if !reviewer_dispatched && matches!(&v, ReviewVerdict::Passed { .. }) {
                return terminal_sqlx(&mut *db, run, "failed", Some("invalid_response"), false)
                    .await;
            }
            let Some(v) = chat::combine(run, v) else {
                return terminal_sqlx(
                    &mut *db,
                    run,
                    "failed",
                    Some("reply_too_large"),
                    reviewer_dispatched,
                )
                .await;
            };
            // A check failure from the approved baseline script remains an
            // immediate finding, not permission to contact a model. Otherwise
            // settle this leg and serialize the FIFO fence with publication.
            let state = match &v {
                ReviewVerdict::Passed { .. } => "passed",
                ReviewVerdict::Findings { .. } => "findings",
            };
            terminal_sqlx(&mut *db, run, state, None, reviewer_dispatched).await?;
            if reviewer_dispatched && let Some(ordinal) = chat::next_sqlx(&mut *db, rid).await? {
                let attempt = enqueue_sqlx(&mut *db, rid, false, None, Some(s.reviewer()?)).await?;
                return chat::bind_sqlx(&mut *db, &attempt, chat::root(run), ordinal, &v).await;
            }
            let change = sqlx::query(
                "UPDATE lifecycle_reviews SET verdict_json=? WHERE review_id=? AND build_id=?
                 AND round=? AND verdict_json IS NULL",
            )
            .bind(serde_json::to_string(&v)?)
            .bind(rid)
            .bind(&g.build)
            .bind(g.round)
            .execute(&mut *db)
            .await?;
            if change.rows_affected() != 1 {
                return Err(STALE);
            }
            match v {
                ReviewVerdict::Passed { .. } => {
                    g.change_sqlx(&mut *db, "in_review", g.round, Some(rid), None)
                        .await
                }
                ReviewVerdict::Findings { .. } => {
                    let (start, budget, direction) = window_sqlx(&mut *db, &g.build).await?;
                    if g.round.checked_sub(start).is_none_or(|n| n >= budget) {
                        return g
                            .change_sqlx(
                                &mut *db,
                                "build",
                                g.round,
                                Some(rid),
                                Some("verify_budget"),
                            )
                            .await;
                    }
                    g.change_sqlx(&mut *db, "build", g.round, Some(rid), Some("verify_rework"))
                        .await?;
                    enqueue_sqlx(&mut *db, rid, true, direction.as_deref(), None).await?;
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
    pub async fn preflight_sqlx(&self, db: &mut SqliteConnection) -> Res<Option<Option<Snapshot>>> {
        let m = &self.mission;
        let previous: Option<String> = sqlx::query_scalar(
            "SELECT payload FROM verify_requests WHERE mission_id=? AND request_id=?",
        )
        .bind(m)
        .bind(&self.request.request_id)
        .fetch_optional(&mut *db)
        .await?;
        if let Some(old) = previous {
            return if old == serde_json::to_string(&self.action)? {
                Ok(None)
            } else {
                Err(Fault("idempotency_conflict"))
            };
        }
        mission_exists_sqlx(&mut *db, m).await?;
        if let Some(rid) = self.action.review_id() {
            let exists: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM lifecycle_reviews JOIN build_authorizations USING(build_id)
                 WHERE mission_id=? AND review_id=?)",
            )
            .bind(m)
            .bind(rid)
            .fetch_one(&mut *db)
            .await?;
            if !exists {
                return Err(Fault("review_not_found"));
            }
        }
        let snapshot = load_sqlx(&mut *db, m).await?;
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
                                        | "verify_evidence_required"
                                        | "verify_worker_integrated"
                                        | "verify_stale"
                                )
                            ) || (s.owns(run) && run.state == "failed"))))
            }
            Action::Retry { .. } => {
                (s.owns(run) && matches!(run.state.as_str(), "failed" | "interrupted"))
                    || (run.leader
                        && run.state == "failed"
                        && g.blocker.as_deref() == Some("verify_evidence_required"))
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
    pub async fn apply_sqlx(
        &self,
        db: &mut SqliteConnection,
        before: Option<Snapshot>,
        unchanged: bool,
    ) -> Res<Res<bool>> {
        let Some(current) = self.preflight_sqlx(&mut *db).await? else {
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
                invalidate_sqlx(&mut *db, &s).await?;
                if !matches!(self.action, Action::Resume) {
                    return Ok(Err(STALE));
                }
            } else if let Action::Rework { direction, .. } = &self.action {
                if g.blocker.as_deref() != Some("verify_evidence_required") {
                    sqlx::query(
                        "INSERT INTO verify_windows VALUES(?,?,3,?,?) ON CONFLICT(build_id) DO UPDATE SET
                         start_round=excluded.start_round,direction=excluded.direction,request_id=excluded.request_id",
                    )
                    .bind(&g.build)
                    .bind(g.round)
                    .bind(direction)
                    .bind(&self.request.request_id)
                    .execute(&mut *db)
                    .await?;
                }
                g.change_sqlx(&mut *db, "build", g.round, Some(rid), Some("verify_rework"))
                    .await?;
                enqueue_sqlx(&mut *db, rid, true, Some(direction), None).await?;
            } else {
                // Retry and Resume All continue this review, never a new
                // preference. Pre-upgrade runs used the frozen Leader.
                // Retrying an evidence request returns to the same rework
                // window, so it never resets the repair budget.
                if run.leader && g.blocker.as_deref() == Some("verify_evidence_required") {
                    g.change_sqlx(&mut *db, "build", g.round, Some(rid), Some("verify_rework"))
                        .await?;
                }
                let reviewer = if run.leader {
                    None
                } else {
                    Some(
                        run.reviewer
                            .as_ref()
                            .unwrap_or(&s.ledger.as_ref().ok_or(STALE)?.leader),
                    )
                };
                let attempt = enqueue_sqlx(
                    &mut *db,
                    rid,
                    run.leader,
                    run.direction.as_deref(),
                    reviewer,
                )
                .await?;
                if let Some(check) = &run.follow_up {
                    chat::bind_sqlx(&mut *db, &attempt, &check.root, check.ordinal, &check.prior)
                        .await?;
                }
            }
        }
        sqlx::query("INSERT INTO verify_requests VALUES(?,?,?)")
            .bind(&self.mission)
            .bind(&self.request.request_id)
            .bind(serde_json::to_string(&self.action)?)
            .execute(&mut *db)
            .await?;
        Ok(Ok(true))
    }
}

pub(super) async fn mission_exists_sqlx(db: &mut SqliteConnection, m: &str) -> Res<()> {
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM mission_approvals WHERE mission_id=?)")
            .bind(m)
            .fetch_one(&mut *db)
            .await?;
    if !exists {
        return Err(Fault("mission_not_found"));
    }
    Ok(())
}

pub(super) async fn view(db: &mut reylo::sqlx::SqliteConnection, m: &str) -> Res<Value> {
    use reylo::sqlx::{self, Row as _};
    let exists = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM mission_approvals WHERE mission_id=?)",
    )
    .bind(m)
    .fetch_one(&mut *db)
    .await?;
    if !exists {
        return Err(Fault("mission_not_found"));
    }
    let mut out = json!({
        "review":null, "run_id":null, "state":"waiting", "verdict":null,
        "partial_text":"", "error_code":null, "blocking_project_id":null
    });
    let row = sqlx::query(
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
    ).bind(m).fetch_optional(&mut *db).await?;
    if let Some(r) = row {
        let mut error: Option<String> = r.try_get(5)?;
        out["blocking_project_id"] = json!(r.try_get::<Option<String>, _>(6)?);
        if let Some(state) = r.try_get::<Option<String>, _>(2)? {
            let input: ReviewInput = serde_json::from_str(&r.try_get::<String, _>(0)?)?;
            let result: Option<ReviewVerdict> = r
                .try_get::<Option<String>, _>(1)?
                .as_deref()
                .map(serde_json::from_str)
                .transpose()?;
            let active = r.try_get::<Option<String>, _>(8)? == r.try_get::<Option<String>, _>(9)?;
            let blocker: Option<String> = r.try_get(7)?;
            let text: String = r.try_get(3)?;
            let stale = !active && state == "passed";
            if stale {
                error = Some("stale_state".into());
            } else if active {
                error = blocker
                    .filter(|v| v.starts_with("verify_") && v != "verify_rework")
                    .or(r.try_get(10)?)
                    .or(r.try_get(4)?);
            } else {
                error = error.or(r.try_get(4)?);
            }
            out["review"] = json!(input);
            out["run_id"] = json!(r.try_get::<String, _>(12)?);
            out["state"] = json!(if stale { "failed" } else { &state });
            out["partial_text"] = json!(if review::safe(&text) {
                &text
            } else {
                "[redacted]"
            });
            // Keep earlier physical attempts inspectable without presenting
            // their partial text as part of the new verdict or seeding it.
            if let Some(rid) = r.try_get::<Option<String>, _>(9)? {
                let prior = sqlx::query_as::<_, (String, String, String, Option<String>, String)>(
                    "SELECT v.run_id,v.partial_text,v.state,v.error_code,n.successor
                     FROM verify_native_successors n JOIN verify_runs v ON v.run_id=n.prior
                     WHERE v.review_id=? ORDER BY v.seq DESC LIMIT 8",
                )
                .bind(rid)
                .fetch_all(&mut *db)
                .await?;
                let history: Vec<Value> = prior.into_iter()
                    .map(|(run, text, state, error, successor)| json!({
                        "run_id": run, "state": state, "error_code": error, "successor": successor,
                        "partial_text": if review::safe(&text) { text } else { "[redacted]".into() },
                    })).collect();
                if !history.is_empty() {
                    out["prior_attempts"] = json!(history);
                }
            }
            if !stale {
                out["verdict"] = json!(result);
                if let Some(receipt) = r.try_get::<Option<String>, _>(11)? {
                    out["check_receipt"] = serde_json::from_str(&receipt)?;
                }
            }
        }
        out["error_code"] = json!(error);
    }
    Ok(out)
}
