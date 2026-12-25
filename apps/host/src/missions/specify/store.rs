use super::{Fault, INVALID, LARGE, ResultOf, STORE, context, references};
use crate::db;
use reylo::sqlx::{self, Connection as _, SqliteConnection};
use sakti_protocol::*;

pub(super) async fn recover(db: &mut SqliteConnection) -> sqlx::Result<()> {
    for table in [
        "mission_delivery_gate",
        "specify_turns",
        "specify_revisions",
        "specify_revision_references",
        "specify_approvals",
        "specify_operations",
        "orchestration_submissions",
        "orchestration_approvals",
    ] {
        sqlx::query_scalar::<_, i64>("SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?")
            .bind(table)
            .fetch_one(&mut *db)
            .await?;
    }
    sqlx::query(
        "SELECT turn_id,seal,checkpoint,position,continuity,witness FROM leader_session_turns LIMIT 0",
    )
    .fetch_optional(&mut *db)
    .await?;
    sqlx::query("SELECT prior,successor FROM leader_recovery_successors LIMIT 0")
        .fetch_optional(&mut *db)
        .await?;
    // Even a committed recovery reservation may have lost its owner. Startup is
    // not a second click and never launches a queued recovery successor.
    sqlx::query(
        "UPDATE specify_turns SET state='interrupted',error='host_interrupted',
        dispatch_evidence='not_dispatched' WHERE state='queued' AND turn_id IN
        (SELECT successor FROM leader_recovery_successors)",
    )
    .execute(&mut *db)
    .await?;
    sqlx::query(
        "UPDATE specify_turns SET state='interrupted',error='host_interrupted',
         dispatch_evidence='dispatched' WHERE state='running'",
    )
    .execute(db)
    .await?;
    Ok(())
}

pub(super) struct Gate {
    pub current: u32,
    pub approved: Option<u32>,
    build: Option<String>,
}
const GATE_ROW: &str =
    "SELECT spec_revision,approved_revision,build_id FROM mission_delivery_gate WHERE mission_id=?";
// A Mission has at most one immutable Build. Its gate is set in the same
// transaction as authorization; lifecycle_state may follow later (Build, round 1).
// Never substitute a cached Mission.phase for this snapshot.
pub(super) enum Channel {
    Specify(u32),
    Delivery(Delivery),
    Unbound,
}

#[derive(serde::Serialize)]
pub(super) struct Delivery {
    build_id: String,
    revision: u32,
    pub(super) preparation: String,
    preparation_error: Option<String>,
    pub(super) phase: MissionPhase,
    round: u32,
    review_id: Option<String>,
    blocker: Option<String>,
    resume_required: bool,
}

impl Channel {
    pub(super) fn message_revision(&self) -> ResultOf<u32> {
        match self {
            Self::Specify(rev) => Ok(*rev),
            Self::Delivery(d) => Ok(d.revision),
            Self::Unbound => Err(Fault::Code("mission_not_in_specify")),
        }
    }
}

const DELIVERY_ROW: &str = "SELECT b.state,COALESCE(s.phase,'build'),COALESCE(s.round,1),
                    s.review_id,s.blocker,COALESCE(s.resume_required,0),b.error
             FROM build_authorizations b JOIN specify_approvals a USING(mission_id,revision)
             LEFT JOIN lifecycle_state s USING(build_id)
             WHERE b.mission_id=? AND b.build_id=? AND b.revision=?";

type DeliveryRow = (
    String,
    String,
    u32,
    Option<String>,
    Option<String>,
    bool,
    Option<String>,
);

#[expect(
    clippy::result_large_err,
    reason = "Internal single-call helper mapping Option<Gate> to Channel"
)]
fn delivery_key(gate: Option<Gate>) -> Result<(String, u32), Channel> {
    let Some(gate) = gate else {
        return Err(Channel::Specify(0));
    };
    let Some(build) = gate.build else {
        return Err(Channel::Specify(gate.current));
    };
    if gate.approved != Some(gate.current) || context::uuid(&build).ok().as_ref() != Some(&build) {
        return Err(Channel::Unbound);
    }
    Ok((build, gate.current))
}

fn delivery_channel(
    build_id: String,
    revision: u32,
    row: Option<DeliveryRow>,
) -> ResultOf<Channel> {
    let Some((preparation, phase, round, review_id, blocker, resume_required, preparation_error)) =
        row
    else {
        return Ok(Channel::Unbound);
    };
    Ok(Channel::Delivery(Delivery {
        build_id,
        revision,
        preparation,
        preparation_error,
        phase: serde_json::from_value(serde_json::Value::String(phase))?,
        round,
        review_id,
        blocker,
        resume_required,
    }))
}

pub(super) async fn channel_sqlx(db: &mut SqliteConnection, mission: &str) -> ResultOf<Channel> {
    let gate: Option<(u32, Option<u32>, Option<String>)> = sqlx::query_as(GATE_ROW)
        .bind(mission)
        .fetch_optional(&mut *db)
        .await?;
    let (build, revision) = match delivery_key(gate.map(|(current, approved, build)| Gate {
        current,
        approved,
        build,
    })) {
        Ok(key) => key,
        Err(channel) => return Ok(channel),
    };
    let row = sqlx::query_as(DELIVERY_ROW)
        .bind(mission)
        .bind(&build)
        .bind(revision)
        .fetch_optional(db)
        .await?;
    delivery_channel(build, revision, row)
}

pub(super) async fn delivery_context_sqlx(
    c: &mut SqliteConnection,
    m: &Mission,
    d: &Delivery,
    ports: &super::Ports,
    adjustment: bool,
) -> ResultOf<String> {
    let raw: String = sqlx::query_scalar(
        "SELECT specification FROM build_authorizations
         WHERE mission_id=? AND build_id=? AND revision=?",
    )
    .bind(&m.mission_id)
    .bind(&d.build_id)
    .bind(d.revision)
    .fetch_one(&mut *c)
    .await?;
    let frozen: SpecificationRevision = serde_json::from_str(&raw)?;
    if frozen != revision_sqlx(&mut *c, &m.mission_id, d.revision).await? {
        return Err(STORE);
    }
    let pins: Vec<(String, String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT project_id,base_branch,base_commit,state,error FROM build_members
         WHERE build_id=? ORDER BY project_id LIMIT 9",
    )
    .bind(&d.build_id)
    .fetch_all(&mut *c)
    .await?;
    if pins.len() != m.projects.len() || !(1..=8).contains(&pins.len()) {
        return Err(STORE);
    }
    let mut projects = Vec::new();
    for (id, branch, commit, state, error) in pins {
        let member = m
            .projects
            .iter()
            .find(|p| p.project_id == id)
            .ok_or(STORE)?;
        projects.push(serde_json::json!({
            "project_id": id, "name": member.name, "base_branch": branch, "base_commit": commit,
            "preparation":state, "preparation_error":error,
        }));
    }
    let graph = (ports.graph)(&mut *c, &m.mission_id, &d.build_id).await?;
    let review_row: Option<(String, i64, String, String)> = sqlx::query_as(
        "SELECT review_id,round,verdict_json,input_json FROM lifecycle_reviews
         WHERE build_id=? AND round<=? AND verdict_json IS NOT NULL
         ORDER BY round DESC,rowid DESC LIMIT 1",
    )
    .bind(&d.build_id)
    .bind(d.round)
    .fetch_optional(&mut *c)
    .await?;
    let mut review = review_row
        .map(|(review_id, round, verdict_json, input_json)| {
            let verdict: serde_json::Value = serde_json::from_str(&verdict_json)?;
            let input: Option<serde_json::Value> = serde_json::from_str(&input_json).ok();
            let round = u32::try_from(round).map_err(|_| STORE)?;
            Ok::<_, Fault>(serde_json::json!({
                "review_id": review_id, "round": round, "verdict": verdict,
                "candidate_projects": input.as_ref().and_then(|input| input.get("projects")),
            }))
        })
        .transpose()?;
    if let Some(review_id) = d.review_id.as_deref() {
        let has_runs = !cfg!(test)
            || sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='verify_runs')",
            )
            .fetch_one(&mut *c)
            .await?;
        if has_runs {
            let attempt: Option<(String, String, Option<String>)> = sqlx::query_as(
                "SELECT run_id,state,error_code FROM verify_runs
                 WHERE review_id=? AND kind='review' ORDER BY seq DESC LIMIT 1",
            )
            .bind(review_id)
            .fetch_optional(&mut *c)
            .await?;
            if let Some((run_id, state, error)) = attempt {
                let latest = serde_json::json!({
                    "review_id": review_id, "run_id": run_id, "state": state, "error": error,
                });
                review = Some(serde_json::json!({
                    "current_attempt": latest,
                    "last_verdict": review.take(),
                }));
            }
        }
    }
    let merged = if d.phase == MissionPhase::Done {
        let rows: Vec<(String, String, String, String, String)> = sqlx::query_as(
            "SELECT project_id,target_branch,reviewed_mission_commit,merged_commit,review_id
             FROM lifecycle_merged_projects WHERE build_id=?1 ORDER BY project_id",
        )
        .bind(&d.build_id)
        .fetch_all(&mut *c)
        .await?;
        rows.into_iter()
            .map(
                |(project_id, target_branch, reviewed_commit, merged_commit, review_id)| {
                    serde_json::json!({
                        "project_id": project_id,
                        "target_branch": target_branch,
                        "reviewed_commit": reviewed_commit,
                        "merged_commit": merged_commit,
                        "review_id": review_id,
                    })
                },
            )
            .collect()
    } else {
        Vec::new()
    };
    let mut instructions = context::delivery(
        d,
        &frozen,
        &projects,
        &graph,
        review.as_ref(),
        &merged,
        adjustment,
    )?;
    if let Some((submission, mode)) = approved_submission_sqlx(c, &m.mission_id).await? {
        let builder = (mode == sakti_protocol::OrchestrationMode::Seq)
            .then_some(&submission.modes.seq.builder);
        let coverage = submission
            .modes
            .coverage
            .as_ref()
            .map(|coverage| match mode {
                OrchestrationMode::Seq => &coverage.seq,
                OrchestrationMode::Dag => &coverage.dag,
                OrchestrationMode::Max => &coverage.max,
            });
        let approved = serde_json::json!({
            "submission_id": submission.submission_id,
            "revision": submission.revision,
            "mode": mode,
            "builder": builder,
            "steps": submission.modes.steps(mode),
            "coverage": coverage,
        });
        instructions.push_str("\n\nApproved orchestration (Host data): ");
        instructions.push_str(&approved.to_string());
    }
    Ok(instructions)
}

#[derive(Clone)]
pub(super) struct Op {
    pub id: String,
    pub mission: String,
    pub kind: &'static str,
    pub payload: String,
}
type Receipt = (String, String, String, String);
const RECEIPT_ROW: &str =
    "SELECT mission_id,kind,payload,result_key FROM specify_operations WHERE request_id=?";
const INSERT_RECEIPT: &str = "INSERT INTO specify_operations(request_id,mission_id,kind,payload,result_key) VALUES(?,?,?,?,?)";

impl Op {
    pub(super) async fn replay_sqlx(&self, db: &mut SqliteConnection) -> ResultOf<Option<String>> {
        let found = sqlx::query_as(RECEIPT_ROW)
            .bind(&self.id)
            .fetch_optional(db)
            .await?;
        self.match_receipt(found)
    }

    fn match_receipt(&self, found: Option<Receipt>) -> ResultOf<Option<String>> {
        match found {
            Some((m, k, p, key))
                if m == self.mission
                    && k == self.kind
                    && (p == self.payload
                        || (k == "turn"
                            && serde_json::from_str::<serde_json::Value>(&p)
                                .ok()
                                .and_then(|v| v["leader_request"].as_str().map(str::to_owned))
                                .as_ref()
                                == Some(&self.payload))) =>
            {
                Ok(Some(key))
            }
            Some(_) => Err(Fault::Code("request_id_conflict")),
            None => Ok(None),
        }
    }
    pub(super) async fn record_sqlx(&self, db: &mut SqliteConnection, key: &str) -> ResultOf<()> {
        sqlx::query(INSERT_RECEIPT)
            .bind(&self.id)
            .bind(&self.mission)
            .bind(self.kind)
            .bind(&self.payload)
            .bind(key)
            .execute(db)
            .await?;
        Ok(())
    }
}

const ADJUSTMENTS_INSTALLED: &str = "SELECT EXISTS(SELECT 1 FROM sqlite_schema
    WHERE type='table' AND name='leader_adjustment_messages')";

fn append_intervention_reply(reply: &mut String, id: &str, receipt: Option<(String, Option<u32>)>) {
    let note = match receipt {
        Some((state, _)) if state == "holding" =>
            "Affected Work Slices are held. Replacement work has not been published.".to_owned(),
        Some((state, Some(round))) if state == "applied" =>
            format!("Supplemental work was published in Build round {round}. It still needs to run and pass Verify."),
        Some((state, _)) if state == "approval_required" =>
            "Human approval is required to change pinned inputs. The approved revision is unchanged; resolve the scope change before delivery can proceed.".to_owned(),
        Some((state, _)) if state == "stale" =>
            "The adjustment no longer matches the Build or Worker attempts. The hold remains; inspect the current Work Slices before recovery.".to_owned(),
        _ => return,
    };
    let suffix = format!("\n\nHost adjustment {id}: {note}");
    let mut limit = (32768 - suffix.len()).min(reply.len());
    while !reply.is_char_boundary(limit) {
        limit -= 1;
    }
    reply.truncate(limit);
    reply.push_str(&suffix);
}

pub(super) async fn latest_selection(
    db: &mut SqliteConnection,
    m: &Mission,
) -> ResultOf<AgentSelection> {
    let selection: Option<String> = sqlx::query_scalar(
        "SELECT selection FROM specify_turns WHERE mission_id=? ORDER BY seq DESC LIMIT 1",
    )
    .bind(&m.mission_id)
    .fetch_optional(db)
    .await?;
    Ok(selection
        .as_deref()
        .map(serde_json::from_str)
        .transpose()?
        .unwrap_or_else(|| m.leader_selection.clone()))
}
type TurnRow = (
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    String,
);

async fn map_turn_sqlx(
    conn: &mut SqliteConnection,
    (turn_id, request_id, user_text, mut assistant_text, state, error, selection): TurnRow,
    observed: bool,
    adjustments: bool,
) -> ResultOf<MissionTurn> {
    let status = serde_json::from_value(serde_json::Value::String(state))?;
    let activity = if observed {
        db::activity::read_sqlx(
            conn,
            db::activity::Scope::Specify,
            &turn_id,
            status == MissionTurnStatus::Running,
        )
        .await?
    } else {
        None
    };
    if adjustments {
        let receipt =
            sqlx::query_as("SELECT state,published_round FROM leader_adjustments WHERE turn_id=?")
                .bind(&turn_id)
                .fetch_optional(conn)
                .await?;
        append_intervention_reply(&mut assistant_text, &turn_id, receipt);
    }
    Ok(MissionTurn {
        turn_id,
        request_id: Some(request_id),
        origin: MissionTurnOrigin::Message,
        user_text,
        assistant_text,
        status,
        activity,
        error_code: error
            .map(|code| serde_json::from_value(serde_json::Value::String(code)))
            .transpose()?,
        selection: serde_json::from_str(&selection)?,
    })
}

pub(super) async fn turn_sqlx(
    conn: &mut SqliteConnection,
    mission: &str,
    id: &str,
) -> ResultOf<MissionTurn> {
    #[cfg(test)]
    let observed = db::activity::installed_sqlx(&mut *conn).await?;
    #[cfg(not(test))]
    let observed = true;
    let adjustments = sqlx::query_scalar(ADJUSTMENTS_INSTALLED)
        .fetch_one(&mut *conn)
        .await?;
    let row = sqlx::query_as(
        "SELECT turn_id,request_id,prompt,reply,state,error,selection
         FROM specify_turns WHERE mission_id=? AND turn_id=?",
    )
    .bind(mission)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(Fault::Code("turn_not_found"))?;
    map_turn_sqlx(conn, row, observed, adjustments).await
}

pub(super) async fn conversation(
    conn: &mut SqliteConnection,
    m: &Mission,
) -> ResultOf<MissionConversation> {
    // The DTO has no cursor. Return newest whole turns within the snapshot budget plus the legacy origin.
    #[cfg(test)]
    let observed = db::activity::installed_sqlx(&mut *conn).await?;
    #[cfg(not(test))]
    let observed = true;
    let adjustments = sqlx::query_scalar(ADJUSTMENTS_INSTALLED)
        .fetch_one(&mut *conn)
        .await?;
    let mut turns = Vec::new();
    let mut bytes = 0;
    let mut before: Option<i64> = None;
    // Fetch only a small page before projecting related rows on the same connection.
    'pages: for _ in 0..16 {
        let rows = sqlx::query_as::<_, (i64, String, String, String, String, String, Option<String>, String)>(
            "SELECT seq,turn_id,request_id,prompt,reply,state,error,selection
             FROM specify_turns WHERE mission_id=?1 AND (?2 IS NULL OR seq<?2)
             AND NOT EXISTS (
                SELECT 1 FROM specify_operations o WHERE o.kind='turn' AND o.result_key=specify_turns.turn_id
                AND json_extract(o.payload,'$.source')='kickoff'
             ) ORDER BY seq DESC LIMIT 16",
        )
        .bind(&m.mission_id)
        .bind(before)
        .fetch_all(&mut *conn)
        .await?;
        let last_page = rows.len() < 16;
        for (seq, id, request, prompt, reply, state, error, selection) in rows {
            before = Some(seq);
            let row = (id, request, prompt, reply, state, error, selection);
            let turn = map_turn_sqlx(conn, row, observed, adjustments).await?;
            bytes += serde_json::to_vec(&turn)?.len();
            if bytes > 1024 * 1024 {
                break 'pages;
            }
            turns.push(turn);
        }
        if last_page {
            break;
        }
    }
    let default_selection = turns
        .first()
        .map(|t| t.selection.clone())
        .unwrap_or_else(|| m.leader_selection.clone());
    let mut initial = context::initial(m);
    let cancelled = sqlx::query_as(
        "SELECT turn_id,request_id,prompt,reply,state,error,selection
         FROM specify_turns WHERE mission_id=? AND turn_id=? AND state='cancelled'",
    )
    .bind(&m.mission_id)
    .bind(&m.leader_attempt.attempt_id)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(row) = cancelled {
        let stopped = map_turn_sqlx(conn, row, observed, adjustments).await?;
        initial.assistant_text = stopped.assistant_text;
        initial.status = stopped.status;
        initial.error_code = stopped.error_code;
    }
    turns.push(initial);
    turns.reverse();
    Ok(MissionConversation {
        mission_id: m.mission_id.clone(),
        conversation_id: m.conversation_id.clone(),
        can_message_leader: channel_sqlx(conn, &m.mission_id)
            .await?
            .message_revision()
            .is_ok(),
        default_selection,
        turns,
    })
}
pub(super) async fn history_sqlx(
    db: &mut SqliteConnection,
    mission: &Mission,
    turn: &str,
) -> ResultOf<Vec<sakti_runtime_contract::ContextExchange>> {
    use sakti_runtime_contract::ContextExchange;

    let before: i64 = sqlx::query_scalar("SELECT seq FROM specify_turns WHERE turn_id=?")
        .bind(turn)
        .fetch_one(&mut *db)
        .await?;
    let mut cursor = before;
    let mut bytes = 0;
    let mut history = Vec::new();
    const PAGE_SIZE: i64 = 16;
    loop {
        let rows = sqlx::query_as::<_, (i64, String, String)>(
            "SELECT seq,prompt,reply FROM specify_turns WHERE mission_id=? AND state='completed'
             AND seq<? ORDER BY seq DESC LIMIT ?",
        )
        .bind(&mission.mission_id)
        .bind(cursor)
        .bind(PAGE_SIZE)
        .fetch_all(&mut *db)
        .await?;
        let last_page = rows.len() < PAGE_SIZE as usize;
        for (seq, user, assistant) in rows {
            bytes += user.len() + assistant.len();
            if bytes > 65536 {
                history.reverse();
                return Ok(history);
            }
            cursor = seq;
            history.push(ContextExchange { user, assistant });
        }
        if last_page {
            break;
        }
    }
    let first = context::initial(mission);
    if first.status == MissionTurnStatus::Completed
        && bytes + first.user_text.len() + first.assistant_text.len() <= 65536
    {
        let recorded: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM specify_turns WHERE mission_id=? AND turn_id=?)",
        )
        .bind(&mission.mission_id)
        .bind(&mission.leader_attempt.attempt_id)
        .fetch_one(db)
        .await?;
        if !recorded {
            history.push(ContextExchange {
                user: first.user_text,
                assistant: first.assistant_text,
            });
        }
    }
    history.reverse();
    Ok(history)
}
pub(super) async fn idle(db: &mut SqliteConnection, m: &Mission) -> ResultOf<()> {
    let busy: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM specify_turns WHERE mission_id=? AND state IN ('queued','running'))",
    ).bind(&m.mission_id).fetch_one(&mut *db).await?;
    // In the joined service this also serializes against a lease acquired by the old retry router.
    let has_legacy: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='mission_attempts')",
    )
    .fetch_one(&mut *db)
    .await?;
    let legacy = has_legacy && sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM mission_attempts WHERE mission_id=? AND state IN ('queued','running'))",
    ).bind(&m.mission_id).fetch_one(db).await?;
    if busy
        || legacy
        || matches!(
            m.leader_attempt.status,
            LeaderAttemptStatus::Queued | LeaderAttemptStatus::Running
        )
    {
        return Err(Fault::Code("conversation_busy"));
    }
    Ok(())
}
pub(super) async fn accept(
    db: &mut SqliteConnection,
    m: &Mission,
    op: &Op,
    req: &SubmitMissionTurn,
    selection: &AgentSelection,
) -> ResultOf<(bool, MissionTurn)> {
    if let Some(id) = op.replay_sqlx(db).await? {
        return Ok((false, turn_sqlx(db, &op.mission, &id).await?));
    }
    // BEGIN IMMEDIATE covers replay, both gate reads, idle, append and receipt.
    let rev = channel_sqlx(db, &op.mission).await?.message_revision()?;
    idle(db, m).await?;
    let id = uuid::Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO specify_turns(turn_id,mission_id,request_id,prompt,selection,revision_at_submit,state)
         VALUES(?,?,?,?,?,?,'queued')",
    )
    .bind(&id)
    .bind(&op.mission)
    .bind(&op.id)
    .bind(&req.text)
    .bind(serde_json::to_string(selection)?)
    .bind(rev)
    .execute(&mut *db)
    .await?;
    if let Some(build) = &req.recovery_build_id
        && sqlx::query(
            "INSERT INTO leader_build_recovery
             SELECT ?1,b.build_id,(SELECT count(*) FROM build_operations WHERE build_id=b.build_id)
             FROM build_authorizations b JOIN mission_delivery_gate g USING(build_id,mission_id)
             LEFT JOIN lifecycle_state s USING(build_id)
             WHERE b.mission_id=?2 AND b.build_id=?3 AND b.state IN ('failed','interrupted')
               AND b.revision=g.spec_revision AND b.revision=g.approved_revision
               AND coalesce(s.phase,'build')='build'",
        )
        .bind(&id)
        .bind(&op.mission)
        .bind(build)
        .execute(&mut *db)
        .await?
        .rows_affected()
            != 1
    {
        return Err(Fault::Code("build_recovery_stale"));
    }
    Op {
        payload: super::unified::tagged(
            &op.payload,
            "human",
            &super::unified::stamp_sqlx(db, &m.mission_id).await?,
        ),
        ..op.clone()
    }
    .record_sqlx(db, &id)
    .await?;
    if sqlx::query_scalar::<_, bool>(ADJUSTMENTS_INSTALLED)
        .fetch_one(&mut *db)
        .await?
    {
        // Capture eligibility at human submit, not by classifying later prose
        // or silently upgrading a queued Specify turn when Build starts.
        sqlx::query(
            "INSERT INTO leader_adjustment_messages
             SELECT ?1,b.mission_id,a.conversation_id,?2,b.build_id,b.revision,
                    l.phase,l.round,l.version,l.review_id
               FROM mission_approvals a JOIN build_authorizations b USING(mission_id)
               JOIN mission_delivery_gate g USING(build_id,mission_id)
               JOIN lifecycle_state l USING(build_id)
              WHERE a.mission_id=?3 AND a.conversation_id=?4 AND b.revision=?5
                AND b.state='ready' AND b.revision=g.spec_revision AND b.revision=g.approved_revision
                AND l.resume_required=0 AND l.blocker IS NULL
                AND ((l.phase='build' AND l.review_id IS NULL)
                     OR (l.phase IN ('verify','in_review') AND l.review_id IS NOT NULL))",
        )
        .bind(&id)
        .bind(&op.id)
        .bind(&op.mission)
        .bind(&m.conversation_id)
        .bind(rev)
        .execute(&mut *db)
        .await?;
    }
    Ok((true, turn_sqlx(db, &op.mission, &id).await?))
}
pub(super) async fn cancel(
    db: &mut SqliteConnection,
    op: &Op,
    id: &str,
    legacy: &str,
) -> ResultOf<MissionTurn> {
    if let Some(key) = op.replay_sqlx(db).await? {
        return turn_sqlx(db, &op.mission, &key).await;
    }
    if id == legacy {
        return Err(Fault::Code("turn_conflict"));
    }
    let t = turn_sqlx(db, &op.mission, id).await?;
    let update = match t.status {
        MissionTurnStatus::Queued => {
            "UPDATE specify_turns SET cancel_requested=1,state='cancelled',
                error='user_cancelled',dispatch_evidence='not_dispatched' WHERE turn_id=?"
        }
        MissionTurnStatus::Running => "UPDATE specify_turns SET cancel_requested=1 WHERE turn_id=?",
        _ => return Err(Fault::Code("turn_conflict")),
    };
    sqlx::query(update).bind(id).execute(&mut *db).await?;
    op.record_sqlx(db, id).await?;
    turn_sqlx(db, &op.mission, id).await
}

pub(super) async fn check_leader(
    db: &mut SqliteConnection,
    mission: &str,
    turn: &str,
    selection: &AgentSelection,
    expected: u32,
) -> ResultOf<()> {
    let active: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM specify_turns
         WHERE mission_id=? AND turn_id=? AND selection=? AND revision_at_submit=?
           AND state='running' AND cancel_requested=0)",
    )
    .bind(mission)
    .bind(turn)
    .bind(serde_json::to_string(selection)?)
    .bind(expected)
    .fetch_one(db)
    .await?;
    active.then_some(()).ok_or(Fault::Code("turn_conflict"))
}

// Called only inside the turn's IMMEDIATE completion transaction. A rejected
// or stale proposal must neither erase the reply nor leave a partial revision.
pub(super) async fn publish_proposal(
    db: &mut SqliteConnection,
    mission: &str,
    turn: &str,
    selection: &AgentSelection,
    candidate: ResultOf<references::Captured>,
) -> ResultOf<Option<SpecificationRevision>> {
    let mut savepoint = db.begin().await?;
    let saved = match candidate {
        Ok(proposal) => {
            proposal
                .save_leader(&mut savepoint, mission, turn, selection)
                .await
        }
        Err(error) => Err(error),
    };
    let (revision, notice) = match saved {
        Ok((revision, notice)) => {
            savepoint.commit().await?;
            (Some(revision), notice)
        }
        Err(e) => {
            savepoint.rollback().await?;
            tracing::info!(reason = e.code(), "Specify proposal not saved");
            (None, not_saved_notice(e.code()))
        }
    };
    append_notice(db, mission, turn, &notice).await?;
    Ok(revision)
}

// Report the authoritative outcome to the model without losing an already
// committed reply. Never truncate a reply or a path.
pub(super) fn not_saved_notice(reason: &str) -> String {
    format!(
        "\n\nHost: Specification proposal not saved ({reason}). \
         The saved revision, attached documents, and orchestration submission are unchanged."
    )
}

pub(super) async fn append_notice(
    db: &mut SqliteConnection,
    mission: &str,
    turn: &str,
    notice: &str,
) -> ResultOf<()> {
    sqlx::query(
        "UPDATE specify_turns SET reply=reply || ?1 WHERE mission_id=?2 AND turn_id=?3
         AND state='running' AND length(CAST(reply || ?1 AS BLOB)) <= 32768",
    )
    .bind(notice)
    .bind(mission)
    .bind(turn)
    .execute(db)
    .await?;
    Ok(())
}

type RevisionRow = (String, Option<String>, String);
const REVISION_ROW: &str =
    "SELECT origin,source_turn_id,content FROM specify_revisions WHERE mission_id=? AND revision=?";

pub(super) fn parse_revision(
    mission_id: String,
    revision: u32,
    (origin, source_turn_id, content): RevisionRow,
) -> ResultOf<SpecificationRevision> {
    Ok(SpecificationRevision {
        mission_id,
        revision,
        origin: serde_json::from_value(serde_json::Value::String(origin))?,
        source_turn_id,
        content: serde_json::from_str(&content)?,
    })
}

pub(super) async fn revision_sqlx(
    db: &mut SqliteConnection,
    mission: &str,
    number: u32,
) -> ResultOf<SpecificationRevision> {
    let row = sqlx::query_as(REVISION_ROW)
        .bind(mission)
        .bind(number)
        .fetch_optional(db)
        .await?
        .ok_or(Fault::Code("specification_not_found"))?;
    parse_revision(mission.to_owned(), number, row)
}

pub(super) async fn specification_sqlx(
    db: &mut SqliteConnection,
    mission: &str,
) -> ResultOf<MissionSpecification> {
    let gate: Option<(u32, Option<u32>)> = sqlx::query_as(
        "SELECT spec_revision,approved_revision FROM mission_delivery_gate WHERE mission_id=?",
    )
    .bind(mission)
    .fetch_optional(&mut *db)
    .await?;
    let (current, approved_revision) = if let Some((revision, approved)) = gate {
        (Some(revision_sqlx(db, mission, revision).await?), approved)
    } else {
        (None, None)
    };
    Ok(MissionSpecification {
        mission_id: mission.to_owned(),
        current,
        approved_revision,
    })
}
pub(super) async fn save_sqlx(
    db: &mut SqliteConnection,
    op: &Op,
    expected: u32,
    content: &SpecificationContent,
) -> ResultOf<(bool, SpecificationRevision)> {
    if let Some(revision) = replay_revision_sqlx(db, op).await? {
        return Ok((false, revision));
    }
    check_expected_sqlx(db, &op.mission, expected).await?;
    if expected == u32::MAX {
        return Err(Fault::Code("revision_exhausted"));
    }
    let mut content = content.clone();
    if content.deliverables.is_none() && expected != 0 {
        content.deliverables = revision_sqlx(db, &op.mission, expected)
            .await?
            .content
            .deliverables;
    }
    if let Some(deliverables) = &content.deliverables {
        let projects = mission_members(db, &op.mission)
            .await?
            .into_iter()
            .collect::<Vec<_>>();
        let references = references::reference_ids(db, &op.mission, expected).await?;
        validate_deliverables(deliverables, &projects, &references)
            .map_err(|error| Fault::Code(error.code.as_str()))?;
    }
    let (created, revision) = insert_revision_sqlx(db, op, expected, &content).await?;
    if created && expected != 0 {
        references::inherit_sqlx(db, &op.mission, expected, revision.revision).await?;
    }
    if created {
        references::persist_check(db, &revision, expected, None).await?;
    }
    Ok((created, revision))
}

pub(super) async fn insert_revision_sqlx(
    db: &mut SqliteConnection,
    op: &Op,
    expected: u32,
    content: &SpecificationContent,
) -> ResultOf<(bool, SpecificationRevision)> {
    if let Some(revision) = replay_revision_sqlx(db, op).await? {
        return Ok((false, revision));
    }
    let revision = append_revision(db, &op.mission, expected, content, None).await?;
    op.record_sqlx(db, &revision.revision.to_string()).await?;
    Ok((true, revision))
}

pub(super) async fn append_revision(
    db: &mut SqliteConnection,
    mission: &str,
    expected: u32,
    content: &SpecificationContent,
    source: Option<&str>,
) -> ResultOf<SpecificationRevision> {
    check_expected_sqlx(db, mission, expected).await?;
    let number = expected
        .checked_add(1)
        .ok_or(Fault::Code("revision_exhausted"))?;
    sqlx::query(
        "INSERT INTO specify_revisions(mission_id,revision,origin,source_turn_id,content)
         VALUES(?,?,?,?,?)",
    )
    .bind(mission)
    .bind(number)
    .bind(if source.is_some() { "leader" } else { "user" })
    .bind(source)
    .bind(serde_json::to_string(content)?)
    .execute(&mut *db)
    .await?;
    if expected == 0 {
        sqlx::query("INSERT INTO mission_delivery_gate(mission_id,spec_revision) VALUES(?,?)")
            .bind(mission)
            .bind(number)
            .execute(&mut *db)
            .await?;
    } else {
        let change = sqlx::query(
            "UPDATE mission_delivery_gate SET spec_revision=?
             WHERE mission_id=? AND spec_revision=? AND build_id IS NULL",
        )
        .bind(number)
        .bind(mission)
        .bind(expected)
        .execute(&mut *db)
        .await?;
        if change.rows_affected() != 1 {
            return Err(STORE);
        }
    }
    revision_sqlx(db, mission, number).await
}

pub(super) async fn replay_revision_sqlx(
    db: &mut SqliteConnection,
    op: &Op,
) -> ResultOf<Option<SpecificationRevision>> {
    let Some(key) = op.replay_sqlx(db).await? else {
        return Ok(None);
    };
    let revision = key.parse().map_err(|_| STORE)?;
    Ok(Some(revision_sqlx(db, &op.mission, revision).await?))
}

pub(super) async fn check_expected_sqlx(
    db: &mut SqliteConnection,
    mission: &str,
    expected: u32,
) -> ResultOf<()> {
    let current = editable_sqlx(db, mission).await?;
    if current != expected {
        return Err(Fault::Stale(Box::new(
            specification_sqlx(db, mission).await?,
        )));
    }
    Ok(())
}

pub(super) async fn editable_sqlx(db: &mut SqliteConnection, mission: &str) -> ResultOf<u32> {
    let gate: Option<(u32, Option<u32>, Option<String>)> = sqlx::query_as(GATE_ROW)
        .bind(mission)
        .fetch_optional(&mut *db)
        .await?;
    match gate {
        Some((_, _, Some(_))) => Err(Fault::Code("mission_not_in_specify")),
        Some((current, _, None)) => Ok(current),
        None => Ok(0),
    }
}

pub(super) async fn approve(
    db: &mut SqliteConnection,
    op: &Op,
    n: u32,
) -> ResultOf<SpecificationRevision> {
    if let Some(r) = replay_revision_sqlx(db, op).await? {
        return Ok(r);
    }
    let m = &op.mission;
    check_expected_sqlx(db, m, n).await?;
    let r = revision_sqlx(db, m, n).await?;
    // Approval can only seal the same, still-valid bytes the preview returned.
    references::load_sqlx(db, m, n).await?;
    sqlx::query("INSERT OR IGNORE INTO specify_approvals(mission_id,revision) VALUES(?,?)")
        .bind(m)
        .bind(n)
        .execute(&mut *db)
        .await?;
    let update = sqlx::query(
        "UPDATE mission_delivery_gate SET approved_revision=?1
         WHERE mission_id=?2 AND spec_revision=?1 AND build_id IS NULL",
    )
    .bind(n)
    .bind(m)
    .execute(&mut *db)
    .await?;
    if update.rows_affected() != 1 {
        return Err(STORE);
    }
    op.record_sqlx(db, &n.to_string()).await?;
    Ok(r)
}

// The latest accepted plan set for one exact revision. Older submissions stay
// readable for audit, but only the newest one can be approved.
const LATEST_SUBMISSION: &str = "SELECT payload FROM orchestration_submissions
     WHERE mission_id=?1 AND revision=?2 ORDER BY rowid DESC LIMIT 1";

fn parse_submission(raw: &str, revision: u32) -> ResultOf<OrchestrationSubmission> {
    let submission: OrchestrationSubmission = serde_json::from_str(raw)?;
    let id = &submission.submission_id;
    if submission.revision != revision
        || context::uuid(id).ok().as_ref() != Some(id)
        || context::uuid(&submission.source_turn_id).ok().as_ref()
            != Some(&submission.source_turn_id)
    {
        return Err(STORE);
    }
    Ok(submission)
}

async fn latest_submission(
    db: &mut SqliteConnection,
    mission: &str,
    revision: u32,
) -> ResultOf<Option<OrchestrationSubmission>> {
    let raw: Option<String> = sqlx::query_scalar(LATEST_SUBMISSION)
        .bind(mission)
        .bind(revision)
        .fetch_optional(&mut *db)
        .await?;
    raw.map(|raw| parse_submission(&raw, revision)).transpose()
}

async fn load_submission(
    db: &mut SqliteConnection,
    mission: &str,
    submission_id: &str,
    revision: u32,
) -> ResultOf<OrchestrationSubmission> {
    let raw: Option<String> = sqlx::query_scalar(
        "SELECT payload FROM orchestration_submissions
         WHERE mission_id=? AND submission_id=? AND revision=?",
    )
    .bind(mission)
    .bind(submission_id)
    .bind(revision)
    .fetch_optional(&mut *db)
    .await?;
    let raw = raw.ok_or(Fault::Code("orchestration_not_found"))?;
    let submission = parse_submission(&raw, revision)?;
    if submission.submission_id != submission_id {
        return Err(STORE);
    }
    Ok(submission)
}

async fn mission_members(
    db: &mut SqliteConnection,
    mission: &str,
) -> ResultOf<std::collections::BTreeSet<String>> {
    let ids =
        sqlx::query_scalar("SELECT project_id FROM mission_members WHERE mission_id=? LIMIT 9")
            .bind(mission)
            .fetch_all(&mut *db)
            .await?;
    references::validate_members(ids.into_iter().collect())
}

// One immutable plan set per accepted submit. An identical resubmission replays
// the stored id; a changed plan set supersedes it and gets a new id.
pub(super) async fn save_submission_sqlx(
    db: &mut SqliteConnection,
    mission: &str,
    turn: &str,
    expected: u32,
    submit: &SubmitOrchestration,
) -> ResultOf<OrchestrationSubmission> {
    if submit.revision == 0 || submit.revision != expected {
        return Err(INVALID);
    }
    check_expected_sqlx(db, mission, expected).await?;
    let projects = mission_members(db, mission).await?;
    submit
        .modes
        .validate(&projects.iter().cloned().collect::<Vec<_>>())
        .map_err(Fault::Code)?;
    let specification = revision_sqlx(db, mission, expected).await?;
    if let Some(deliverables) = &specification.content.deliverables {
        submit
            .modes
            .validate_coverage(deliverables)
            .map_err(|error| Fault::Code(error.code.as_str()))?;
    } else if submit.modes.coverage.is_some() {
        return Err(Fault::Code("deliverables_required"));
    }
    if let Some(previous) = latest_submission(db, mission, expected).await?
        && previous.modes == submit.modes
    {
        return Ok(previous);
    }
    let submission = OrchestrationSubmission {
        submission_id: uuid::Uuid::new_v4().to_string(),
        revision: expected,
        modes: submit.modes.clone(),
        source_turn_id: turn.to_owned(),
    };
    let payload = serde_json::to_string(&submission)?;
    if payload.len() > 128 * 1024 {
        return Err(LARGE);
    }
    sqlx::query(
        "INSERT INTO orchestration_submissions(mission_id,submission_id,revision,payload)
         VALUES(?,?,?,?)",
    )
    .bind(mission)
    .bind(&submission.submission_id)
    .bind(expected)
    .bind(&payload)
    .execute(&mut *db)
    .await?;
    load_submission(db, mission, &submission.submission_id, expected).await
}

// A rejected plan set must not roll back the completed reply or the revision.
pub(super) async fn publish_submission(
    db: &mut SqliteConnection,
    mission: &str,
    turn: &str,
    expected: u32,
    submit: SubmitOrchestration,
) -> ResultOf<Option<OrchestrationSubmission>> {
    let mut savepoint = db.begin().await?;
    let saved = save_submission_sqlx(&mut savepoint, mission, turn, expected, &submit).await;
    let (submission, notice) = match saved {
        Ok(submission) => {
            savepoint.commit().await?;
            let notice = format!(
                "\n\nHost: Orchestration submission {} saved for revision {} with seq, dag, and max previews (not approved).",
                submission.submission_id, submission.revision
            );
            (Some(submission), notice)
        }
        Err(e) => {
            savepoint.rollback().await?;
            tracing::info!(reason = e.code(), "Orchestration submission not saved");
            (
                None,
                format!(
                    "\n\nHost: Orchestration submission not saved ({}). The specification revision and any earlier submission are unchanged.",
                    e.code()
                ),
            )
        }
    };
    append_notice(db, mission, turn, &notice).await?;
    Ok(submission)
}

pub(super) async fn submission_sqlx(
    db: &mut SqliteConnection,
    mission: &str,
) -> ResultOf<Option<OrchestrationSubmission>> {
    let current: Option<u32> =
        sqlx::query_scalar("SELECT spec_revision FROM mission_delivery_gate WHERE mission_id=?")
            .bind(mission)
            .fetch_optional(&mut *db)
            .await?;
    match current {
        Some(revision) => latest_submission(db, mission, revision).await,
        None => Ok(None),
    }
}

#[cfg(test)]
impl Op {
    // Replay an accepted approval by its request id, including after Build began.
    pub(super) async fn replay_orchestration_sqlx(
        &self,
        db: &mut SqliteConnection,
    ) -> ResultOf<Option<OrchestrationSubmission>> {
        let previous: Option<(String, String, u32, String)> = sqlx::query_as(
            "SELECT mission_id,submission_id,revision,mode FROM orchestration_approvals
             WHERE request_id=?",
        )
        .bind(&self.id)
        .fetch_optional(&mut *db)
        .await?;
        let Some((mission, submission_id, revision, mode)) = previous else {
            return Ok(None);
        };
        if mission != self.mission {
            return Err(Fault::Code("request_id_conflict"));
        }
        let expected: ApproveOrchestration = serde_json::from_str(&self.payload)?;
        if submission_id != expected.submission_id
            || revision != expected.revision
            || mode != expected.mode.as_str()
        {
            return Err(Fault::Code("request_id_conflict"));
        }
        load_submission(db, &mission, &submission_id, revision)
            .await
            .map(Some)
    }
}

// Compare-and-set against the current revision and the newest submission for it,
// then persist the authorization independently of later drafts or settings.
#[cfg(test)]
pub(super) async fn approve_orchestration_sqlx(
    db: &mut SqliteConnection,
    op: &Op,
) -> ResultOf<OrchestrationSubmission> {
    if let Some(previous) = op.replay_orchestration_sqlx(db).await? {
        return Ok(previous);
    }
    let approve: ApproveOrchestration = serde_json::from_str(&op.payload)?;
    if approve.revision == 0 {
        return Err(INVALID);
    }
    let gate: Option<(u32, Option<String>)> = sqlx::query_as(GATE_ROW_REVISION)
        .bind(&op.mission)
        .fetch_optional(&mut *db)
        .await?;
    let Some((current, build)) = gate else {
        return Err(Fault::Code("mission_not_in_specify"));
    };
    if build.is_some() {
        return Err(Fault::Code("mission_not_in_specify"));
    }
    if current != approve.revision {
        return Err(Fault::Stale(Box::new(
            specification_sqlx(db, &op.mission).await?,
        )));
    }
    if latest_submission(db, &op.mission, current)
        .await?
        .map(|submission| submission.submission_id)
        .as_deref()
        != Some(approve.submission_id.as_str())
    {
        return Err(Fault::Code("orchestration_conflict"));
    }
    sqlx::query(
        "INSERT INTO orchestration_approvals(mission_id,submission_id,revision,mode,request_id)
         VALUES(?,?,?,?,?)
         ON CONFLICT(mission_id) DO UPDATE SET submission_id=excluded.submission_id,
         revision=excluded.revision,mode=excluded.mode,request_id=excluded.request_id",
    )
    .bind(&op.mission)
    .bind(&approve.submission_id)
    .bind(approve.revision)
    .bind(approve.mode.as_str())
    .bind(&op.id)
    .execute(&mut *db)
    .await?;
    load_submission(db, &op.mission, &approve.submission_id, approve.revision).await
}

pub(crate) async fn approved_submission_sqlx(
    db: &mut SqliteConnection,
    mission: &str,
) -> ResultOf<Option<(OrchestrationSubmission, OrchestrationMode)>> {
    if cfg!(test)
        && !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='orchestration_approvals')",
        )
        .fetch_one(&mut *db)
        .await?
    {
        return Ok(None);
    }
    let row: Option<(String, u32, String)> = sqlx::query_as(
        "SELECT submission_id,revision,mode FROM orchestration_approvals WHERE mission_id=?",
    )
    .bind(mission)
    .fetch_optional(&mut *db)
    .await?;
    let Some((submission_id, revision, mode)) = row else {
        return Ok(None);
    };
    let mode: OrchestrationMode = serde_json::from_value(serde_json::Value::String(mode))?;
    let submission = load_submission(db, mission, &submission_id, revision).await?;
    Ok(Some((submission, mode)))
}

#[cfg(test)]
const GATE_ROW_REVISION: &str =
    "SELECT spec_revision,build_id FROM mission_delivery_gate WHERE mission_id=?";
