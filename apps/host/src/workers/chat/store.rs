use super::{
    Error, MAX_SAFE, Result, canonical, valid_text,
    wire::{
        ChatMessage, FinishChat, Handoff, HandoffReceipt, ModelChange, Page, SendMessage,
        UserControl, WorkerChat, WorkerReply,
    },
};
use crate::{
    builds::git,
    db::{self, Policy, connect_sqlite, write_sqlite_with},
    lifecycle_contract::{SliceDeclaration, resolve_worker},
    work_slices::store::{self as slices, Lookup},
};
use reylo::sqlx::{self, Connection as _, Row as _, SqliteConnection, sqlite::SqliteRow};
use sakti_protocol::{
    AgentSelection, ProposalProject, SpecificationContent, SpecificationRevision, ToolActivity,
    ToolKind, ToolStatus, TurnActivity,
};
use std::path::PathBuf;

const CURRENT_WORKER_SQL: &str = "SELECT attempt_id FROM lifecycle_current_workers
                 WHERE build_id=? AND slice_id=? AND project_id=?";
const OWNED_ATTEMPT_SQL: &str = "SELECT build_id=? AND slice_id=? AND project_id=?
                 FROM lifecycle_worker_attempts WHERE attempt_id=?";
const SPEC_REVISION_SQL: &str =
    "SELECT origin,source_turn_id,content FROM specify_revisions JOIN specify_approvals
             USING(mission_id,revision) WHERE mission_id=? AND revision=?";
const PROJECT_MEMBER_SQL: &str =
    "SELECT m.project_json,p.root_path,p.common_dir FROM mission_members m
                 JOIN projects p USING(project_id) WHERE m.mission_id=? AND m.project_id=?";
const DEP_COMPLETED_SQL: &str = "SELECT EXISTS(SELECT 1 FROM lifecycle_integrations
                 JOIN lifecycle_current_workers USING(attempt_id,build_id,slice_id,project_id)
                 JOIN lifecycle_worker_attempts USING(attempt_id,build_id,slice_id,project_id)
                 WHERE build_id=? AND slice_id=? AND state='completed')";
const AUTHORIZED_SQL: &str = "SELECT k.selection_json,h.clean_oid,r.operation_id
             FROM lifecycle_worker_attempts w
             JOIN lifecycle_current_workers x USING(attempt_id,build_id,slice_id,project_id)
             JOIN slice_attempts a USING(attempt_id,build_id,slice_id,project_id,base_commit,branch,path,directory_id)
             JOIN lifecycle_state s USING(build_id)
             JOIN worker_control k USING(attempt_id)
             LEFT JOIN worker_modes m USING(build_id)
             LEFT JOIN worker_chat_attempts h USING(attempt_id)
             LEFT JOIN worker_runs r ON r.attempt_id=w.attempt_id AND r.generation=(
                 SELECT max(generation) FROM worker_runs WHERE attempt_id=w.attempt_id)
             WHERE w.attempt_id=? AND w.build_id=? AND w.slice_id=? AND w.project_id=?
               AND a.state='prepared' AND w.error_code IS NULL AND k.intent IS NULL
               AND s.phase='build' AND s.resume_required=0
               AND w.permission_mode=coalesce(m.mode,'full_access')
               AND (k.permission_id IS NULL OR w.state='waiting_permission' OR EXISTS(
                    SELECT 1 FROM worker_permissions p WHERE p.attempt_id=w.attempt_id
                     AND p.permission_id=k.permission_id AND p.decision IS NOT NULL))
               AND NOT EXISTS (SELECT 1 FROM lifecycle_completed_attempts c WHERE c.attempt_id=w.attempt_id)
               AND NOT EXISTS (SELECT 1 FROM lifecycle_integrations i
                    WHERE i.build_id=w.build_id AND i.slice_id=w.slice_id)
               AND NOT EXISTS (SELECT 1 FROM worker_chat_messages msg
                    WHERE msg.attempt_id=w.attempt_id AND (
                      (msg.status IN ('uncertain','undelivered','failed')
                       AND NOT EXISTS (SELECT 1 FROM worker_stop_boundaries h WHERE h.operation_id=msg.operation_id)
                       AND NOT (msg.status='undelivered' AND EXISTS (
                         SELECT 1 FROM worker_operation_models models
                         JOIN worker_runs stopped USING(operation_id)
                         WHERE stopped.operation_id=msg.operation_id
                           AND stopped.dispatch='not_dispatched' AND stopped.reaped=1
                           AND models.selection!=models.previous)))
                      OR (msg.operation_id IS NOT NULL AND NOT EXISTS (
                        SELECT 1 FROM worker_runs bound WHERE bound.attempt_id=w.attempt_id
                        AND bound.operation_id=msg.operation_id))))
               AND NOT EXISTS (SELECT 1 FROM worker_runs old
                    WHERE old.attempt_id=w.attempt_id AND old.reaped=0 AND old.generation<>w.version)
               AND NOT EXISTS (SELECT 1 FROM worker_action_requests p
                    WHERE p.attempt_id=w.attempt_id AND p.disposition='open'
                    AND NOT EXISTS (SELECT 1 FROM worker_live_actions v WHERE v.permission_id=p.permission_id))
               AND (
                 (w.state='prepared' AND k.safe=1
                   AND (r.generation IS NULL OR (r.reaped=1 AND (
                     (r.dispatch='dispatched' AND (r.error_code IS NULL OR EXISTS(
                       SELECT 1 FROM worker_stop_boundaries h WHERE h.operation_id=r.operation_id)))
                     OR (r.dispatch='not_dispatched' AND (r.error_code IS NULL OR r.error_code='host_interrupted'
                       OR EXISTS(SELECT 1 FROM worker_operation_models model
                         WHERE model.operation_id=r.operation_id AND model.selection!=model.previous)))))))
                 OR (w.state='starting' AND k.safe=1 AND r.generation=w.version
                     AND r.dispatch='not_dispatched' AND r.reaped=0 AND r.error_code IS NULL)
                 OR (w.state='running' AND r.generation=w.version AND r.reaped=0
                     AND r.dispatch IN ('unknown','dispatched') AND r.error_code IS NULL)
                 OR (w.state='waiting_permission' AND k.safe=1 AND k.checkpoint IS NOT NULL
                     AND r.reaped=1 AND r.dispatch='dispatched' AND r.error_code IS NULL
                     AND EXISTS (SELECT 1 FROM worker_permissions p
                         WHERE p.attempt_id=w.attempt_id AND p.permission_id=k.permission_id
                           AND p.operation_id=r.operation_id AND p.decision IS NULL AND p.applied_by IS NULL))
               )";
const QUEUE_FULL_SQL: &str = "SELECT count(*)>=8 FROM worker_chat_messages
                 WHERE attempt_id=? AND status IN ('queued','dispatching')";
const CHAT_STATE_SQL: &str = "SELECT state FROM worker_chat_attempts WHERE attempt_id=?";
const EFFECTIVE_SELECTION_SQL: &str = "SELECT coalesce((SELECT m.selection FROM worker_runs r
          LEFT JOIN worker_operation_models m USING(operation_id)
          WHERE r.attempt_id=k.attempt_id AND r.dispatch='dispatched'
          ORDER BY r.generation DESC LIMIT 1),k.selection_json)
         FROM worker_control k WHERE attempt_id=?";
const EXISTING_MESSAGE_SQL: &str =
    "SELECT m.seq,m.attempt_id,m.request_id,m.text,m.status,r.generation,m.operation_id IS NOT NULL,s.selection
         FROM worker_chat_messages m LEFT JOIN worker_runs r USING(operation_id,attempt_id)
         LEFT JOIN worker_message_models s USING(seq)
         WHERE m.attempt_id=? AND m.request_id=?";
const SWITCH_BLOCKED_SQL: &str =
    "SELECT coalesce((SELECT mode FROM worker_modes WHERE build_id=?1),'full_access')!='full_access'
                    OR EXISTS(SELECT 1 FROM worker_chat_messages WHERE attempt_id=?2 AND status='queued')";
const QUEUE_SWITCH_BLOCKED_SQL: &str =
    "SELECT EXISTS(SELECT 1 FROM worker_chat_messages m JOIN worker_message_models s USING(seq)
         WHERE m.attempt_id=?1 AND m.status IN ('queued','dispatching')
           AND json_extract(s.selection,'$.configuration.agent_id')!=json_extract(?2,'$.configuration.agent_id'))";
const NATIVE_DISPATCH_TABLE_SQL: &str =
    "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table'
         AND name='worker_native_dispatches')";
const NATIVE_MODEL_USED_SQL: &str =
    "SELECT EXISTS(SELECT 1 FROM worker_native_dispatches d JOIN worker_runs r USING(operation_id)
         WHERE d.attempt_id=? AND r.dispatch='dispatched')";

async fn read_tx<T>(
    root: PathBuf,
    work: impl AsyncFnOnce(&mut SqliteConnection) -> Result<T>,
) -> Result<T> {
    let file = root.join("host.sqlite3");
    if !file.symlink_metadata().is_ok_and(|meta| meta.is_file()) {
        return Err(Error::Store);
    }
    let mut db = connect_sqlite(&file, Policy::ChatRead).await?;
    let mut tx = db.begin().await?;
    let value = work(&mut tx).await?;
    tx.commit().await?;
    Ok(value)
}

async fn write_tx<T>(
    root: PathBuf,
    work: impl AsyncFnOnce(&mut SqliteConnection) -> Result<T>,
) -> Result<T> {
    let file = root.join("host.sqlite3");
    if !file.symlink_metadata().is_ok_and(|meta| meta.is_file()) {
        return Err(Error::Store);
    }
    write_sqlite_with(&file, Policy::Worker, work).await
}

fn invalid_store() -> sqlx::Error {
    sqlx::Error::Protocol("Invalid worker chat store row".into())
}

fn to_i64(n: u64) -> sqlx::Result<i64> {
    i64::try_from(n).map_err(|_| invalid_store())
}

fn to_u64(n: i64) -> sqlx::Result<u64> {
    u64::try_from(n).map_err(|_| invalid_store())
}

fn counter_u64(n: u64) -> sqlx::Result<u64> {
    (1..=MAX_SAFE)
        .contains(&n)
        .then_some(n)
        .ok_or_else(invalid_store)
}

fn counter_i64(n: i64) -> sqlx::Result<u64> {
    counter_u64(to_u64(n)?)
}

async fn approved_selection_sqlx(
    db: &mut SqliteConnection,
    mid: &str,
) -> sqlx::Result<(String, AgentSelection)> {
    let raw: String =
        sqlx::query_scalar("SELECT selection_json FROM mission_approvals WHERE mission_id=?")
            .bind(mid)
            .fetch_one(db)
            .await?;
    let approved = serde_json::from_str(&raw).map_err(|_| invalid_store())?;
    Ok((raw, approved))
}

async fn ledger_sqlx(
    db: &mut SqliteConnection,
    build: &str,
) -> sqlx::Result<Option<slices::Ledger>> {
    let row: Option<(String, u32, String)> = sqlx::query_as(
        "SELECT b.mission_id,b.revision,b.specification FROM build_authorizations b
         JOIN mission_delivery_gate d USING(mission_id,build_id)
         WHERE b.build_id=? AND b.state='ready' AND d.approved_revision=b.revision
           AND d.spec_revision=b.revision
           AND NOT EXISTS (SELECT 1 FROM build_members m WHERE m.build_id=b.build_id AND m.state!='ready')
           AND (SELECT count(*) FROM build_members m WHERE m.build_id=b.build_id) =
               (SELECT count(*) FROM mission_members m WHERE m.mission_id=b.mission_id)",
    )
    .bind(build)
    .fetch_optional(&mut *db)
    .await?;
    let Some((mission, revision, specification)) = row else {
        return Ok(None);
    };
    type MemberRow = (String, String, String, String, String, String, String, bool);
    let rows: Vec<MemberRow> =
        sqlx::query_as(
            "SELECT m.project_id,m.base_branch,m.base_commit,m.branch,m.location,m.path,m.directory_id,
                    a.project_id IS NOT NULL
             FROM build_members m LEFT JOIN mission_members a ON a.mission_id=? AND a.project_id=m.project_id
             WHERE m.build_id=? ORDER BY m.project_id",
        )
        .bind(&mission)
        .bind(build)
        .fetch_all(db)
        .await?;
    let mut members = Vec::with_capacity(rows.len());
    for (id, base_branch, base_commit, branch, location, path, directory_id, present) in rows {
        if !present {
            return Err(invalid_store());
        }
        members.push(slices::Member {
            id,
            base_branch,
            base_commit,
            branch,
            location,
            path,
            directory_id,
        });
    }
    if slices::uuid(&mission).as_ref() != Some(&mission)
        || slices::uuid(build).as_deref() != Some(build)
        || !(1..=8).contains(&members.len())
        || members.iter().any(|m| {
            slices::uuid(&m.id).as_ref() != Some(&m.id)
                || m.branch != format!("sakti/m/{mission}/{}", m.id)
                || !git::branch(&m.base_branch)
                || !git::oid(&m.base_commit)
        })
    {
        return Err(invalid_store());
    }
    Ok(Some(slices::Ledger {
        mission,
        build: build.into(),
        revision,
        specification,
        members,
    }))
}

struct Scope {
    mission: String,
    build: String,
    slice: SliceDeclaration,
    current: Option<String>,
}

impl Scope {
    // An explicit historical attempt must still belong to this graph declaration.
    // Never infer ownership from a message, an operation ID or the request body.
    async fn lookup_sqlx(
        db: &mut SqliteConnection,
        mission: String,
        sid: &str,
        requested: Option<&str>,
    ) -> Result<Self> {
        let graph = match slices::lookup_sqlx(&mut *db, &mission).await? {
            Lookup::MissingMission => return Err(Error::MissingMission),
            Lookup::MissingBuild => return Err(Error::MissingSlice),
            Lookup::Found(graph) => graph,
        };
        let item = graph
            .slices
            .iter()
            .find(|s| s.slice().id == sid)
            .ok_or(Error::MissingSlice)?;
        let slice = item.slice();
        let reservation = item.attempt.as_ref().map(|a| a.attempt_id.as_str());
        let current = sqlx::query_scalar::<_, String>(CURRENT_WORKER_SQL)
            .bind(&graph.build_id)
            .bind(sid)
            .bind(&slice.project_id)
            .fetch_optional(&mut *db)
            .await?
            .or_else(|| reservation.map(str::to_owned));
        if let Some(aid) = requested.or(current.as_deref()) {
            let owned = sqlx::query_scalar::<_, bool>(OWNED_ATTEMPT_SQL)
                .bind(&graph.build_id)
                .bind(sid)
                .bind(&slice.project_id)
                .bind(aid)
                .fetch_optional(&mut *db)
                .await?;
            if !canonical(aid) || !owned.unwrap_or(reservation == Some(aid)) {
                return Err(Error::MissingAttempt);
            }
        }
        Ok(Self {
            mission,
            build: graph.build_id,
            slice,
            current,
        })
    }

    // This is the read-only subset of Worker launch authorization. In particular
    // use the approved content and project registrations, not merely ready=true.
    async fn approved_sqlx(&self, db: &mut SqliteConnection, selection: &str) -> Result<bool> {
        let Some(ledger) = ledger_sqlx(&mut *db, &self.build).await? else {
            return Ok(false);
        };
        let (_, approved) = approved_selection_sqlx(&mut *db, &self.mission).await?;
        let expected = resolve_worker(self.slice.worker.as_ref(), &approved);
        if ledger.mission != self.mission
            || serde_json::from_str::<AgentSelection>(selection).ok() != Some(expected)
        {
            return Ok(false);
        }
        let Ok(spec) = serde_json::from_str::<SpecificationRevision>(&ledger.specification) else {
            return Ok(false);
        };
        let revision: Option<(String, Option<String>, String)> = sqlx::query_as(SPEC_REVISION_SQL)
            .bind(&self.mission)
            .bind(ledger.revision)
            .fetch_optional(&mut *db)
            .await?;
        let Some((origin, source, content)) = revision else {
            return Ok(false);
        };
        if spec.mission_id != self.mission
            || spec.revision != ledger.revision
            || serde_json::to_value(spec.origin).ok() != Some(serde_json::Value::String(origin))
            || spec.source_turn_id != source
            || serde_json::from_str::<SpecificationContent>(&content).ok() != Some(spec.content)
        {
            return Ok(false);
        }
        for member in ledger.members {
            let project: Option<(String, String, String)> = sqlx::query_as(PROJECT_MEMBER_SQL)
                .bind(&self.mission)
                .bind(&member.id)
                .fetch_optional(&mut *db)
                .await?;
            let Some((raw, root, common)) = project else {
                return Ok(false);
            };
            let (Ok(project), Ok(location)) = (
                serde_json::from_str::<ProposalProject>(&raw),
                serde_json::from_str::<git::Location>(&member.location),
            ) else {
                return Ok(false);
            };
            if project.project_id != member.id
                || project.base_branch != member.base_branch
                || location.root != std::path::Path::new(&root)
                || location.common != std::path::Path::new(&common)
            {
                return Ok(false);
            }
        }
        for dep in &self.slice.depends_on {
            let completed: bool = sqlx::query_scalar(DEP_COMPLETED_SQL)
                .bind(&self.build)
                .bind(dep)
                .fetch_one(&mut *db)
                .await?;
            if !completed {
                return Ok(false);
            }
        }
        Ok(true)
    }

    // safe is a *restart* proof. A live running operation has safe=0 from
    // begin() until reap. Only its exact current generation may stand in for it.
    async fn authorized_sqlx(&self, db: &mut SqliteConnection, aid: &str) -> Result<bool> {
        let binding: Option<(String, Option<String>, Option<String>)> =
            sqlx::query_as(AUTHORIZED_SQL)
                .bind(aid)
                .bind(&self.build)
                .bind(&self.slice.id)
                .bind(&self.slice.project_id)
                .fetch_optional(&mut *db)
                .await?;
        let Some((selection, oid, op)) = binding else {
            return Ok(false);
        };
        if oid.as_deref().is_some_and(|s| !git::oid(s))
            || op.as_deref().is_some_and(|id| !canonical(id))
        {
            return Ok(false);
        }
        self.approved_sqlx(db, &selection).await
    }

    async fn gate_sqlx(
        &self,
        db: &mut SqliteConnection,
        aid: &str,
        state: Option<&str>,
        finish: bool,
    ) -> Result<()> {
        if self.current.as_deref() != Some(aid) {
            return Err(Error::Stale);
        }
        if matches!(state, Some("closing" | "closed")) {
            return Err(Error::Closed);
        }
        if !self.authorized_sqlx(&mut *db, aid).await? {
            return Err(Error::Stale);
        }
        if finish && state != Some("open") {
            return Err(Error::Closed);
        }
        if !finish
            && sqlx::query_scalar::<_, bool>(QUEUE_FULL_SQL)
                .bind(aid)
                .fetch_one(&mut *db)
                .await?
        {
            return Err(Error::Full);
        }
        Ok(())
    }
}

async fn state_sqlx(db: &mut SqliteConnection, aid: &str) -> Result<Option<String>> {
    let state: Option<String> = sqlx::query_scalar(CHAT_STATE_SQL)
        .bind(aid)
        .fetch_optional(db)
        .await?;
    match state.as_deref() {
        None | Some("open" | "closing" | "closed") => Ok(state),
        _ => Err(Error::Store),
    }
}

/// Never reflect arbitrary journal text (including an unknown provider error).
fn code(value: String) -> &'static str {
    const KNOWN: &[&str] = &[
        "auth_required",
        "runtime_unavailable",
        "index_unavailable",
        "unsupported_configuration",
        "policy_unsupported",
        "protocol_error",
        "runtime_timeout",
        "runtime_cancelled",
        "reply_too_large",
        "reap_unconfirmed",
        "host_interrupted",
        "dispatch_uncertain",
        "fresh_approval_required",
        "permission_action_uncertain",
        "invalid_permission",
        "unproven_pause",
        "dirty_worktree",
        "worktree_changed",
        "stale_state",
        "store_unavailable",
        "user_cancelled",
        "preparation_failed",
        "project_unavailable",
        "needs_attention",
    ];
    KNOWN
        .iter()
        .copied()
        .find(|s| *s == value.as_str())
        .unwrap_or("needs_attention")
}

// A LEFT JOIN preserves a queued, unbound message. A non-null link which
// doesn't resolve inside this attempt is corrupt, not a cross-attempt lookup.
fn message_sqlx(row: SqliteRow) -> sqlx::Result<ChatMessage> {
    let value = ChatMessage {
        sequence: counter_i64(row.try_get(0)?)?,
        attempt_id: row.try_get(1)?,
        request_id: row.try_get(2)?,
        text: row.try_get(3)?,
        status: row.try_get(4)?,
        reply_generation: row
            .try_get::<Option<i64>, _>(5)?
            .map(counter_i64)
            .transpose()?,
        selection: selection_column_sqlx(&row, 7)?,
    };
    if !canonical(&value.request_id)
        || !valid_text(&value.text)
        || !matches!(
            value.status.as_str(),
            "queued" | "dispatching" | "replied" | "undelivered" | "uncertain" | "failed"
        )
        || row.try_get::<bool, _>(6)? != value.reply_generation.is_some()
    {
        return Err(invalid_store());
    }
    Ok(value)
}

fn selection_column_sqlx(row: &SqliteRow, index: usize) -> sqlx::Result<Option<AgentSelection>> {
    row.try_get::<Option<String>, _>(index)?
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(|_| invalid_store())
}

async fn effective_selection_sqlx(db: &mut SqliteConnection, aid: &str) -> Result<Option<String>> {
    Ok(sqlx::query_scalar(EFFECTIVE_SELECTION_SQL)
        .bind(aid)
        .fetch_optional(db)
        .await?)
}

async fn existing_sqlx(
    db: &mut SqliteConnection,
    aid: &str,
    rid: &str,
) -> Result<Option<ChatMessage>> {
    Ok(sqlx::query(EXISTING_MESSAGE_SQL)
        .bind(aid)
        .bind(rid)
        .try_map(message_sqlx)
        .fetch_optional(db)
        .await?)
}

pub(super) async fn send(
    root: PathBuf,
    mid: String,
    sid: String,
    req: SendMessage,
) -> Result<(bool, ChatMessage)> {
    write_tx(root, async move |db| enqueue_sqlx(db, mid, &sid, req).await).await
}

async fn enqueue_sqlx(
    db: &mut SqliteConnection,
    mid: String,
    sid: &str,
    req: SendMessage,
) -> Result<(bool, ChatMessage)> {
    let aid = req.attempt_id.as_str();
    let scope = Scope::lookup_sqlx(&mut *db, mid, sid, Some(aid)).await?;
    let requested = req
        .selection
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(|_| Error::Invalid)?;
    if let Some(row) = existing_sqlx(&mut *db, aid, &req.request_id).await? {
        let prior: Option<String> = sqlx::query_scalar::<_, Option<String>>(
            "SELECT requested FROM worker_message_models WHERE seq=?",
        )
        .bind(to_i64(row.sequence)?)
        .fetch_optional(&mut *db)
        .await?
        .flatten();
        return if row.text == req.text && requested == prior {
            Ok((false, row))
        } else {
            Err(Error::Conflict)
        };
    }
    let chat = state_sqlx(&mut *db, aid).await?;
    scope
        .gate_sqlx(&mut *db, aid, chat.as_deref(), false)
        .await?;
    let original: String =
        sqlx::query_scalar("SELECT selection_json FROM worker_control WHERE attempt_id=?")
            .bind(aid)
            .fetch_one(&mut *db)
            .await?;
    let effective = effective_selection_sqlx(&mut *db, aid)
        .await?
        .ok_or(Error::Stale)?;
    if let Some(selection) = &req.selection {
        let from: AgentSelection = serde_json::from_str(&effective).map_err(|_| Error::Store)?;
        if !native_models_sqlx(&mut *db, aid).await?
            || !switch_supported(selection)
            || !crate::agents::plan_runtime_enabled(&mut *db, &selection.configuration.agent_id)
                .await?
        {
            return Err(Error::UnsupportedModel);
        }
        if from.configuration.agent_id != selection.configuration.agent_id
            && sqlx::query_scalar::<_, bool>(SWITCH_BLOCKED_SQL)
                .bind(&scope.build)
                .bind(aid)
                .fetch_one(&mut *db)
                .await?
        {
            return Err(Error::SwitchBlocked);
        }
    }
    if sqlx::query_scalar::<_, bool>(QUEUE_SWITCH_BLOCKED_SQL)
        .bind(aid)
        .bind(&effective)
        .fetch_one(&mut *db)
        .await?
    {
        return Err(Error::SwitchBlocked);
    }
    if chat.is_none() {
        sqlx::query("INSERT INTO worker_chat_attempts(attempt_id,state) VALUES(?,'open')")
            .bind(aid)
            .execute(&mut *db)
            .await?;
    }
    let rowid = sqlx::query(
        "INSERT INTO worker_chat_messages(attempt_id,request_id,text,status) VALUES(?,?,?,'queued')",
    )
    .bind(aid)
    .bind(&req.request_id)
    .bind(&req.text)
    .execute(&mut *db)
    .await?
    .last_insert_rowid();
    if requested.is_some() || effective != original {
        sqlx::query("INSERT INTO worker_message_models VALUES(?,?,?)")
            .bind(rowid)
            .bind(&requested)
            .bind(requested.as_ref().unwrap_or(&effective))
            .execute(&mut *db)
            .await?;
    }
    let inserted = existing_sqlx(&mut *db, aid, &req.request_id)
        .await?
        .ok_or(Error::Store)?;
    Ok((true, inserted))
}

// Reuse all normal attempt, ledger, state and queue checks without opening
// a second writer between the observed-graph check and the domain receipt.
#[allow(dead_code)]
pub(crate) async fn toolkit_message_sqlx(
    db: &mut SqliteConnection,
    mission: &str,
    slice: &str,
    attempt: &str,
    text: &str,
) -> sqlx::Result<serde_json::Value> {
    use serde_json::json;
    if !valid_text(text) {
        return Ok(json!({"error":"invalid"}));
    }
    let req = SendMessage {
        attempt_id: attempt.into(),
        request_id: uuid::Uuid::new_v4().to_string(),
        text: text.into(),
        selection: None,
    };
    match enqueue_sqlx(db, mission.into(), slice, req).await {
        Ok((_, row)) => Ok(
            json!({"queued":true,"delivered":false,"request_id":row.request_id,
            "reason":"next_safe_reply_only"}),
        ),
        Err(Error::Store) => Err(invalid_store()),
        Err(Error::Full) => Ok(json!({"error":"blocked","reason":"queue_full"})),
        Err(Error::Closed) => Ok(json!({"error":"blocked","reason":"chat_closed"})),
        Err(_) => Ok(json!({"error":"stale","reason":"attempt_not_eligible"})),
    }
}

pub(super) async fn finish(
    root: PathBuf,
    mid: String,
    sid: String,
    req: FinishChat,
) -> Result<(bool, FinishChat)> {
    write_tx(root, async move |db| {
        let aid = req.attempt_id.as_str();
        let scope = Scope::lookup_sqlx(&mut *db, mid, &sid, Some(aid)).await?;
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM worker_chat_finish_requests WHERE attempt_id=? AND request_id=?)",
        )
        .bind(aid)
        .bind(&req.request_id)
        .fetch_one(&mut *db)
        .await?;
        if exists {
            return Ok((false, req));
        }
        let chat = state_sqlx(&mut *db, aid).await?;
        scope.gate_sqlx(&mut *db, aid, chat.as_deref(), true).await?;
        if sqlx::query(
            "UPDATE worker_chat_attempts SET state='closing' WHERE attempt_id=? AND state='open'",
        )
        .bind(aid)
        .execute(&mut *db)
        .await?
        .rows_affected()
            != 1
        {
            return Err(Error::Closed);
        }
        if sqlx::query(
            "INSERT INTO worker_chat_finish_requests(attempt_id,request_id) VALUES(?,?)",
        )
        .bind(aid)
        .bind(&req.request_id)
        .execute(&mut *db)
        .await?
        .rows_affected()
            != 1
        {
            return Err(Error::Store);
        }
        Ok((true, req))
    })
    .await
}

fn next<T>(rows: &mut Vec<T>, limit: usize, key: impl Fn(&T) -> u64) -> Option<u64> {
    if rows.len() > limit {
        rows.truncate(limit);
        rows.last().map(key)
    } else {
        None
    }
}

async fn activity_sqlx(
    db: &mut SqliteConnection,
    attempt: &str,
    generation: u64,
    running: bool,
) -> sqlx::Result<Option<TurnActivity>> {
    let generation_i64 = to_i64(generation)?;
    let timing: Option<(i64, Option<i64>)> = sqlx::query_as(
        "SELECT a.started_ms,a.ended_ms FROM worker_activity_runs a
         JOIN worker_runs r USING(operation_id) WHERE r.attempt_id=? AND r.generation=?",
    )
    .bind(attempt)
    .bind(generation_i64)
    .fetch_optional(&mut *db)
    .await?;
    let Some((started_ms, ended_ms)) = timing else {
        return Ok(None);
    };
    let mut calls = sqlx::query(
        "SELECT t.ordinal,t.kind,t.path,t.status FROM worker_activity_tools t
         JOIN worker_runs r USING(operation_id) WHERE r.attempt_id=? AND r.generation=?
         ORDER BY t.ordinal LIMIT 65",
    )
    .bind(attempt)
    .bind(generation_i64)
    .try_map(|row: SqliteRow| {
        let kind = match row.try_get::<String, _>(1)?.as_str() {
            "read" => ToolKind::Read,
            "edit" => ToolKind::Edit,
            "write" => ToolKind::Write,
            "search" => ToolKind::Search,
            "command" => ToolKind::Command,
            "other" => ToolKind::Other,
            _ => return Err(invalid_store()),
        };
        let status = match row.try_get::<String, _>(3)?.as_str() {
            "running" if running => ToolStatus::Running,
            "running" => ToolStatus::Interrupted,
            "completed" => ToolStatus::Completed,
            "failed" => ToolStatus::Failed,
            _ => return Err(invalid_store()),
        };
        let ordinal = u32::try_from(row.try_get::<i64, _>(0)?).map_err(|_| invalid_store())?;
        Ok(ToolActivity {
            ordinal,
            kind,
            name: None,
            path: row.try_get(2)?,
            status,
            explore_run: None,
            parent_script_id: None,
            project: None,
            target_summary: None,
            detail_preview: None,
            duration_ms: None,
            parallel_group: None,
        })
    })
    .fetch_all(db)
    .await?;
    let truncated = calls.len() > 64;
    calls.truncate(64);
    Ok(Some(TurnActivity {
        started_ms: to_u64(started_ms)?,
        ended_ms: ended_ms.map(to_u64).transpose()?,
        calls,
        truncated,
        scripts: Vec::new(),
        pending_approval: None,
    }))
}

async fn transcript_sqlx(
    db: &mut SqliteConnection,
    scope: Scope,
    page: Page,
) -> Result<WorkerChat> {
    let mut chat = WorkerChat {
        mission_id: scope.mission.clone(),
        build_id: scope.build.clone(),
        slice_id: scope.slice.id.clone(),
        attempt_id: page.attempt_id.or_else(|| scope.current.clone()),
        chat_state: None,
        can_send: false,
        user_control: None,
        selection: None,
        messages: Vec::new(),
        replies: Vec::new(),
        next_message_cursor: None,
        next_reply_cursor: None,
    };
    let Some(aid) = chat.attempt_id.as_deref() else {
        return if page.after_message == 0 && page.after_reply == 0 {
            Ok(chat)
        } else {
            Err(Error::Invalid)
        };
    };
    let after_message = to_i64(page.after_message)?;
    let after_reply = to_i64(page.after_reply)?;
    let limit = to_i64(
        u64::try_from(page.limit)
            .map_err(|_| Error::Store)?
            .saturating_add(1),
    )?;
    let valid_cursors: bool = sqlx::query_scalar(
        "SELECT (?2=0 OR EXISTS(SELECT 1 FROM worker_chat_messages WHERE attempt_id=?1 AND seq=?2))
            AND (?3=0 OR EXISTS(SELECT 1 FROM worker_runs WHERE attempt_id=?1 AND generation=?3))",
    )
    .bind(aid)
    .bind(after_message)
    .bind(after_reply)
    .fetch_one(&mut *db)
    .await?;
    if !valid_cursors {
        return Err(Error::Invalid);
    }
    chat.chat_state = state_sqlx(&mut *db, aid).await?;
    if scope.current.as_deref() == Some(aid) && user_controls_installed_sqlx(&mut *db).await? {
        if native_models_sqlx(&mut *db, aid).await? {
            chat.selection = effective_selection_sqlx(&mut *db, aid)
                .await?
                .map(|raw| serde_json::from_str(&raw).map_err(|_| Error::Store))
                .transpose()?;
        }
        type ControlRow = (String, bool, Option<String>, bool, bool, bool, bool, bool);
        let control: Option<ControlRow> =
            sqlx::query_as(
                "SELECT w.state,k.safe,k.intent,k.permission_id IS NULL AND k.checkpoint IS NULL,
                   u.attempt_id IS NOT NULL,
                   s.phase='build' AND s.resume_required=0,
                   NOT EXISTS(SELECT 1 FROM worker_runs r WHERE r.attempt_id=w.attempt_id AND r.reaped=0),
                   EXISTS(SELECT 1 FROM worker_leader_notices n WHERE n.attempt_id=w.attempt_id AND n.kind='worker_help_requested')
                 FROM lifecycle_worker_attempts w JOIN worker_control k USING(attempt_id)
                 JOIN lifecycle_state s USING(build_id)
                 LEFT JOIN worker_user_pauses u USING(attempt_id) WHERE w.attempt_id=?",
            )
            .bind(aid)
            .fetch_optional(&mut *db)
            .await?;
        chat.user_control = control.map(
            |(state, safe, intent, clear, paused, build, reaped, help_requested)| {
                let idle = intent.is_none();
                UserControl {
                    can_stop: build
                        && idle
                        && !paused
                        && matches!(state.as_str(), "prepared" | "starting" | "running"),
                    can_resume: build
                        && idle
                        && paused
                        && safe
                        && clear
                        && reaped
                        && matches!(state.as_str(), "paused" | "interrupted"),
                    can_request_help: build
                        && !help_requested
                        && matches!(
                            state.as_str(),
                            "paused" | "interrupted" | "failed" | "needs_attention"
                        ),
                    help_requested,
                    state: if paused {
                        match state.as_str() {
                            "pausing" => "stopping",
                            "needs_attention" | "interrupted" if !reaped => "stop_unconfirmed",
                            _ => "stopped",
                        }
                        .into()
                    } else {
                        "available".into()
                    },
                }
            },
        );
    }
    chat.can_send = match scope
        .gate_sqlx(&mut *db, aid, chat.chat_state.as_deref(), false)
        .await
    {
        Ok(()) => true,
        Err(Error::Stale | Error::Full | Error::Closed) => false,
        Err(err) => return Err(err),
    };
    chat.messages = sqlx::query(
        "SELECT m.seq,m.attempt_id,m.request_id,m.text,m.status,r.generation,m.operation_id IS NOT NULL,s.selection
         FROM worker_chat_messages m LEFT JOIN worker_runs r USING(operation_id,attempt_id)
         LEFT JOIN worker_message_models s USING(seq)
         WHERE m.attempt_id=? AND m.seq>? ORDER BY m.seq LIMIT ?",
    )
    .bind(aid)
    .bind(after_message)
    .bind(limit)
    .try_map(message_sqlx)
    .fetch_all(&mut *db)
    .await?;
    // Only WorkerEvent::Text reaches r.output. No launch payload, permission
    // proof, journal metadata, adapter frame or provider diagnostic is returned.
    // Do not join through the latest binding: a newer reply must never
    // relabel an older one. Standalone v13/v14 readers have no native ledger.
    let native: bool = sqlx::query_scalar(NATIVE_DISPATCH_TABLE_SQL)
        .fetch_one(&mut *db)
        .await?;
    let origin = if native {
        "(SELECT d.origin FROM worker_native_dispatches d
          WHERE d.operation_id=r.operation_id AND d.attempt_id=r.attempt_id
            AND d.generation=r.generation AND r.dispatch='dispatched' AND m.seq IS NOT NULL)"
    } else {
        "NULL"
    };
    let replies_sql = format!(
        "SELECT r.generation,m.seq,r.output,
                r.reaped=0 AND r.error_code IS NULL AND w.version=r.generation
                AND w.state IN ('starting','running','pausing') AND w.error_code IS NULL,
                r.error_code,r.reaped,r.dispatch,{origin},
                CASE WHEN r.dispatch='dispatched' THEN model.previous END,
                CASE WHEN r.dispatch='dispatched' THEN model.selection END,r.operation_id
         FROM worker_runs r JOIN lifecycle_worker_attempts w USING(attempt_id)
         LEFT JOIN worker_chat_messages m ON m.attempt_id=r.attempt_id AND m.operation_id=r.operation_id
         LEFT JOIN worker_operation_models model USING(operation_id)
         WHERE r.attempt_id=? AND r.generation>? ORDER BY r.generation LIMIT ?"
    );
    chat.replies = sqlx::query(sqlx::AssertSqlSafe(replies_sql))
        .bind(aid)
        .bind(after_reply)
        .bind(limit)
        .try_map(|row: SqliteRow| {
            let running = row.try_get::<bool, _>(3)?;
            let error_code = match row.try_get::<Option<String>, _>(4)? {
                Some(value) => Some(code(value)),
                None if !running && !row.try_get::<bool, _>(5)? => Some("reap_unconfirmed"),
                None if !running && row.try_get::<String, _>(6)? == "unknown" => {
                    Some("dispatch_uncertain")
                }
                None => None,
            };
            let context_origin = match row.try_get::<Option<String>, _>(7)?.as_deref() {
                Some("native_resume") => Some("native_resume"),
                Some("transcript_rebuild") => Some("transcript_rebuild"),
                _ => None,
            };
            Ok(WorkerReply {
                context_origin,
                generation: counter_i64(row.try_get(0)?)?,
                operation_id: row.try_get(10)?,
                message_sequence: row
                    .try_get::<Option<i64>, _>(1)?
                    .map(counter_i64)
                    .transpose()?,
                text: row.try_get(2)?,
                running,
                error_code,
                activity: None,
                model_change: selection_column_sqlx(&row, 8)?
                    .zip(selection_column_sqlx(&row, 9)?)
                    .filter(|(from, to)| from.configuration != to.configuration)
                    .map(|(from, to)| ModelChange { from, to }),
            })
        })
        .fetch_all(&mut *db)
        .await?;
    chat.next_message_cursor = next(&mut chat.messages, page.limit, |m| m.sequence);
    chat.next_reply_cursor = next(&mut chat.replies, page.limit, |r| r.generation);
    if !chat.replies.is_empty()
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='worker_activity_tools')",
        )
        .fetch_one(&mut *db)
        .await?
    {
        for reply in &mut chat.replies {
            reply.activity = activity_sqlx(&mut *db, aid, reply.generation, reply.running).await?;
        }
    }
    Ok(chat)
}

async fn user_controls_installed_sqlx(db: &mut SqliteConnection) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='worker_user_pauses')",
    )
    .fetch_one(db)
    .await
}

async fn native_models_sqlx(db: &mut SqliteConnection, aid: &str) -> sqlx::Result<bool> {
    let installed: bool = sqlx::query_scalar(NATIVE_DISPATCH_TABLE_SQL)
        .fetch_one(&mut *db)
        .await?;
    if !installed {
        return Ok(false);
    }
    sqlx::query_scalar(NATIVE_MODEL_USED_SQL)
        .bind(aid)
        .fetch_one(db)
        .await
}

fn switch_supported(to: &AgentSelection) -> bool {
    let target = &to.configuration;
    to.profile_id.is_none()
        && crate::lifecycle_contract::valid_worker(target)
        && target.model.is_some()
        && target.options.len() == 1
        && match target.agent_id.as_str() {
            "codex" => target.options.contains_key("reasoning_effort"),
            "pi" => target.options.contains_key("thought_level"),
            "mistral-vibe" => target.options.contains_key("thinking"),
            _ => false,
        }
}

pub(super) async fn read(
    root: PathBuf,
    mid: String,
    sid: String,
    page: Page,
) -> Result<WorkerChat> {
    read_tx(root, async move |db| {
        let scope = Scope::lookup_sqlx(&mut *db, mid, &sid, page.attempt_id.as_deref()).await?;
        transcript_sqlx(db, scope, page).await
    })
    .await
}

pub(super) async fn read_handoff(
    root: PathBuf,
    mid: String,
    sid: String,
    attempt: String,
) -> Result<HandoffReceipt> {
    let file = root.join("host.sqlite3");
    if !file.symlink_metadata().is_ok_and(|meta| meta.is_file()) {
        return Err(Error::Store);
    }
    let mut db = db::connect_sqlite(&file, Policy::ChatRead).await?;
    let mut tx = db.begin().await?;
    let scope = Scope::lookup_sqlx(&mut tx, mid, &sid, Some(&attempt)).await?;
    let assignment = crate::worker_execution::handoff::read_sqlx(&mut tx, &attempt).await?;
    let handoff = if let Some(assignment) = assignment {
        let spec = assignment.specification;
        let slice = assignment.slice;
        if spec.mission_id != scope.mission
            || slice.id != sid
            || slice.project_id != scope.slice.project_id
        {
            return Err(Error::Store);
        }
        let references = crate::builds::reference_delivery::approved_sqlx(
            &mut tx,
            &scope.build,
            &spec,
            Some(&slice.project_id),
        )
        .await?;
        let project_scope = spec
            .content
            .projects
            .into_iter()
            .find(|project| project.project_id == slice.project_id)
            .map(|project| project.markdown);
        Some(Handoff {
            title: slice.title,
            objective: slice.objective,
            project_id: slice.project_id,
            depends_on: slice.depends_on,
            requirements: assignment.requirements,
            specification_revision: spec.revision,
            specification: spec.content.markdown,
            project_scope,
            references,
        })
    } else {
        None
    };
    tx.commit().await?;
    Ok(HandoffReceipt {
        mission_id: scope.mission,
        build_id: scope.build,
        slice_id: sid,
        attempt_id: attempt,
        handoff,
    })
}
