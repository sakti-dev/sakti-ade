use super::{
    Error, MAX_SAFE, Result, canonical, valid_text,
    wire::{
        ChatMessage, FinishChat, Handoff, HandoffReceipt, ModelChange, Page, SendMessage,
        UserControl, WorkerChat, WorkerReply,
    },
};
use crate::{
    builds::git,
    db,
    lifecycle_contract::{SliceDeclaration, resolve_worker},
    work_slices::store::{self as slices, Lookup},
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use sakti_protocol::{
    AgentSelection, ProposalProject, SpecificationContent, SpecificationRevision, ToolActivity,
    ToolKind, ToolStatus, TurnActivity,
};
use std::path::PathBuf;

async fn transaction<T: Send + 'static>(
    root: PathBuf,
    write: bool,
    work: impl FnOnce(&Connection) -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(move || {
        let file = root.join("host.sqlite3");
        if !file.symlink_metadata().is_ok_and(|meta| meta.is_file()) {
            return Err(Error::Store);
        }
        let (policy, behavior) = if write {
            (db::Policy::Worker, TransactionBehavior::Immediate)
        } else {
            (db::Policy::ChatRead, TransactionBehavior::Deferred)
        };
        let mut db = db::open(file, policy)?;
        let tx = db.transaction_with_behavior(behavior)?;
        let value = work(&tx)?;
        tx.commit()?;
        Ok(value)
    })
    .await
    .map_err(|_| Error::Store)?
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
    fn lookup(
        db: &Connection,
        mission: String,
        sid: &str,
        requested: Option<&str>,
    ) -> Result<Self> {
        let graph = match slices::lookup(db, &mission)? {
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
        let current = db
            .query_row(
                "SELECT attempt_id FROM lifecycle_current_workers
                 WHERE build_id=? AND slice_id=? AND project_id=?",
                params![graph.build_id, sid, slice.project_id],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .or_else(|| reservation.map(str::to_owned));
        if let Some(aid) = requested.or(current.as_deref()) {
            let owned = db
                .query_row(
                    "SELECT build_id=? AND slice_id=? AND project_id=?
                 FROM lifecycle_worker_attempts WHERE attempt_id=?",
                    params![graph.build_id, sid, slice.project_id, aid],
                    |r| r.get::<_, bool>(0),
                )
                .optional()?;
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
    fn approved(&self, db: &Connection, selection: &str) -> Result<bool> {
        let Some(ledger) = slices::ledger(db, &self.build)? else {
            return Ok(false);
        };
        let (_, approved) = slices::approved_selection(db, &self.mission)?;
        let expected = resolve_worker(self.slice.worker.as_ref(), &approved);
        if ledger.mission != self.mission
            || serde_json::from_str::<AgentSelection>(selection).ok() != Some(expected)
        {
            return Ok(false);
        }
        let Ok(spec) = serde_json::from_str::<SpecificationRevision>(&ledger.specification) else {
            return Ok(false);
        };
        let revision = db
            .query_row(
                "SELECT origin,source_turn_id,content FROM specify_revisions JOIN specify_approvals
             USING(mission_id,revision) WHERE mission_id=? AND revision=?",
                params![self.mission, ledger.revision],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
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
            let project = db
                .query_row(
                    "SELECT m.project_json,p.root_path,p.common_dir FROM mission_members m
                 JOIN projects p USING(project_id) WHERE m.mission_id=? AND m.project_id=?",
                    params![self.mission, member.id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                        ))
                    },
                )
                .optional()?;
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
            if !db.query_row(
                "SELECT EXISTS(SELECT 1 FROM lifecycle_integrations
                 JOIN lifecycle_current_workers USING(attempt_id,build_id,slice_id,project_id)
                 JOIN lifecycle_worker_attempts USING(attempt_id,build_id,slice_id,project_id)
                 WHERE build_id=? AND slice_id=? AND state='completed')",
                params![self.build, dep],
                |r| r.get::<_, bool>(0),
            )? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    // safe is a *restart* proof. A live running operation has safe=0 from
    // begin() until reap. Only its exact current generation may stand in for it.
    fn authorized(&self, db: &Connection, aid: &str) -> Result<bool> {
        let binding = db.query_row(
            "SELECT k.selection_json,h.clean_oid,r.operation_id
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
               )",
            params![aid, self.build, self.slice.id, self.slice.project_id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?)),
        ).optional()?;
        let Some((selection, oid, op)) = binding else {
            return Ok(false);
        };
        if oid.as_deref().is_some_and(|s| !git::oid(s))
            || op.as_deref().is_some_and(|id| !canonical(id))
        {
            return Ok(false);
        }
        self.approved(db, &selection)
    }

    fn gate(&self, db: &Connection, aid: &str, state: Option<&str>, finish: bool) -> Result<()> {
        if self.current.as_deref() != Some(aid) {
            return Err(Error::Stale);
        }
        if matches!(state, Some("closing" | "closed")) {
            return Err(Error::Closed);
        }
        if !self.authorized(db, aid)? {
            return Err(Error::Stale);
        }
        if finish && state != Some("open") {
            return Err(Error::Closed);
        }
        if !finish
            && db.query_row(
                "SELECT count(*)>=8 FROM worker_chat_messages
                 WHERE attempt_id=? AND status IN ('queued','dispatching')",
                [aid],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Err(Error::Full);
        }
        Ok(())
    }
}

fn state(db: &Connection, aid: &str) -> Result<Option<String>> {
    let state = db
        .query_row(
            "SELECT state FROM worker_chat_attempts WHERE attempt_id=?",
            [aid],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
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

fn counter(n: u64) -> rusqlite::Result<u64> {
    (1..=MAX_SAFE)
        .contains(&n)
        .then_some(n)
        .ok_or(rusqlite::Error::InvalidQuery)
}

// A LEFT JOIN preserves a queued, unbound message. A non-null link which
// doesn't resolve inside this attempt is corrupt, not a cross-attempt lookup.
fn message(row: &rusqlite::Row<'_>) -> rusqlite::Result<ChatMessage> {
    let value = ChatMessage {
        sequence: counter(row.get(0)?)?,
        attempt_id: row.get(1)?,
        request_id: row.get(2)?,
        text: row.get(3)?,
        status: row.get(4)?,
        reply_generation: row.get::<_, Option<u64>>(5)?.map(counter).transpose()?,
        selection: selection_column(row, 7)?,
    };
    if !canonical(&value.request_id)
        || !valid_text(&value.text)
        || !matches!(
            value.status.as_str(),
            "queued" | "dispatching" | "replied" | "undelivered" | "uncertain" | "failed"
        )
        || row.get::<_, bool>(6)? != value.reply_generation.is_some()
    {
        return Err(rusqlite::Error::InvalidQuery);
    }
    Ok(value)
}

fn selection_column(
    row: &rusqlite::Row<'_>,
    index: usize,
) -> rusqlite::Result<Option<AgentSelection>> {
    row.get::<_, Option<String>>(index)?
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(|_| rusqlite::Error::InvalidQuery)
}

fn effective_selection(db: &Connection, aid: &str) -> Result<Option<String>> {
    Ok(db
        .query_row(
            "SELECT coalesce((SELECT m.selection FROM worker_runs r
          LEFT JOIN worker_operation_models m USING(operation_id)
          WHERE r.attempt_id=k.attempt_id AND r.dispatch='dispatched'
          ORDER BY r.generation DESC LIMIT 1),k.selection_json)
         FROM worker_control k WHERE attempt_id=?",
            [aid],
            |r| r.get(0),
        )
        .optional()?)
}

fn existing(db: &Connection, aid: &str, rid: &str) -> Result<Option<ChatMessage>> {
    Ok(db.query_row(
        "SELECT m.seq,m.attempt_id,m.request_id,m.text,m.status,r.generation,m.operation_id IS NOT NULL,s.selection
         FROM worker_chat_messages m LEFT JOIN worker_runs r USING(operation_id,attempt_id)
         LEFT JOIN worker_message_models s USING(seq)
         WHERE m.attempt_id=? AND m.request_id=?",
        [aid, rid],
        message,
    ).optional()?)
}

pub(super) async fn send(
    root: PathBuf,
    mid: String,
    sid: String,
    req: SendMessage,
) -> Result<(bool, ChatMessage)> {
    transaction(root, true, move |db| enqueue(db, mid, &sid, req)).await
}

fn enqueue(
    db: &Connection,
    mid: String,
    sid: &str,
    req: SendMessage,
) -> Result<(bool, ChatMessage)> {
    let aid = req.attempt_id.as_str();
    let scope = Scope::lookup(db, mid, sid, Some(aid))?;
    let requested = req
        .selection
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(|_| Error::Invalid)?;
    if let Some(row) = existing(db, aid, &req.request_id)? {
        let prior: Option<String> = db
            .query_row(
                "SELECT requested FROM worker_message_models WHERE seq=?",
                [row.sequence],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        return if row.text == req.text && requested == prior {
            Ok((false, row))
        } else {
            Err(Error::Conflict)
        };
    }
    let chat = state(db, aid)?;
    scope.gate(db, aid, chat.as_deref(), false)?;
    let original: String = db.query_row(
        "SELECT selection_json FROM worker_control WHERE attempt_id=?",
        [aid],
        |r| r.get(0),
    )?;
    let effective = effective_selection(db, aid)?.ok_or(Error::Stale)?;
    if let Some(selection) = &req.selection {
        let from: AgentSelection = serde_json::from_str(&effective).map_err(|_| Error::Store)?;
        if !native_models(db, aid)?
            || !switch_supported(selection)
            || !crate::agents::runtime_enabled(db, &selection.configuration.agent_id)?
        {
            return Err(Error::UnsupportedModel);
        }
        if from.configuration.agent_id != selection.configuration.agent_id
            && db.query_row(
                "SELECT coalesce((SELECT mode FROM worker_modes WHERE build_id=?1),'full_access')!='full_access'
                    OR EXISTS(SELECT 1 FROM worker_chat_messages WHERE attempt_id=?2 AND status='queued')",
                params![scope.build, aid], |row| row.get::<_, bool>(0),
            )?
        {
            return Err(Error::SwitchBlocked);
        }
    }
    if db.query_row(
        "SELECT EXISTS(SELECT 1 FROM worker_chat_messages m JOIN worker_message_models s USING(seq)
         WHERE m.attempt_id=?1 AND m.status IN ('queued','dispatching')
           AND json_extract(s.selection,'$.configuration.agent_id')!=json_extract(?2,'$.configuration.agent_id'))",
        params![aid, effective], |row| row.get::<_, bool>(0),
    )? {
        return Err(Error::SwitchBlocked);
    }
    if chat.is_none() {
        db.execute(
            "INSERT INTO worker_chat_attempts(attempt_id,state) VALUES(?,'open')",
            [aid],
        )?;
    }
    db.execute(
            "INSERT INTO worker_chat_messages(attempt_id,request_id,text,status) VALUES(?,?,?,'queued')",
            params![aid, req.request_id, req.text],
        )?;
    if requested.is_some() || effective != original {
        db.execute(
            "INSERT INTO worker_message_models VALUES(?,?,?)",
            params![
                db.last_insert_rowid(),
                requested,
                requested.as_ref().unwrap_or(&effective)
            ],
        )?;
    }
    let inserted = existing(db, aid, &req.request_id)?.ok_or(Error::Store)?;
    Ok((true, inserted))
}

// Reuse all normal attempt, ledger, state and queue checks without opening
// a second writer between the observed-graph check and the domain receipt.
pub(crate) fn toolkit_message(
    tx: &rusqlite::Transaction<'_>,
    mission: &str,
    slice: &str,
    attempt: &str,
    text: &str,
) -> rusqlite::Result<serde_json::Value> {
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
    match enqueue(tx, mission.into(), slice, req) {
        Ok((_, row)) => Ok(
            json!({"queued":true,"delivered":false,"request_id":row.request_id,
            "reason":"next_safe_reply_only"}),
        ),
        Err(Error::Store) => Err(rusqlite::Error::InvalidQuery),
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
    transaction(root, true, move |db| {
        let aid = req.attempt_id.as_str();
        let scope = Scope::lookup(db, mid, &sid, Some(aid))?;
        if db.query_row(
            "SELECT EXISTS(SELECT 1 FROM worker_chat_finish_requests WHERE attempt_id=? AND request_id=?)",
            [aid, req.request_id.as_str()],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok((false, req));
        }
        scope.gate(db, aid, state(db, aid)?.as_deref(), true)?;
        if db.execute(
            "UPDATE worker_chat_attempts SET state='closing' WHERE attempt_id=? AND state='open'",
            [aid],
        )? != 1 {
            return Err(Error::Closed);
        }
        if db.execute(
            "INSERT INTO worker_chat_finish_requests(attempt_id,request_id) VALUES(?,?)",
            [aid, req.request_id.as_str()],
        )? != 1 {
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

fn activity(
    db: &Connection,
    attempt: &str,
    generation: u64,
    running: bool,
) -> rusqlite::Result<Option<TurnActivity>> {
    let timing = db
        .query_row(
            "SELECT a.started_ms,a.ended_ms FROM worker_activity_runs a
         JOIN worker_runs r USING(operation_id) WHERE r.attempt_id=? AND r.generation=?",
            params![attempt, generation],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((started_ms, ended_ms)) = timing else {
        return Ok(None);
    };
    let mut q = db.prepare(
        "SELECT t.ordinal,t.kind,t.path,t.status FROM worker_activity_tools t
         JOIN worker_runs r USING(operation_id) WHERE r.attempt_id=? AND r.generation=?
         ORDER BY t.ordinal LIMIT 65",
    )?;
    let mut calls = q
        .query_map(params![attempt, generation], |row| {
            let kind = match row.get::<_, String>(1)?.as_str() {
                "read" => ToolKind::Read,
                "edit" => ToolKind::Edit,
                "write" => ToolKind::Write,
                "search" => ToolKind::Search,
                "command" => ToolKind::Command,
                "other" => ToolKind::Other,
                _ => return Err(rusqlite::Error::InvalidQuery),
            };
            let status = match row.get::<_, String>(3)?.as_str() {
                "running" if running => ToolStatus::Running,
                "running" => ToolStatus::Interrupted,
                "completed" => ToolStatus::Completed,
                "failed" => ToolStatus::Failed,
                _ => return Err(rusqlite::Error::InvalidQuery),
            };
            Ok(ToolActivity {
                ordinal: row.get(0)?,
                kind,
                name: None,
                path: row.get(2)?,
                status,
                explore_run: None,
                parent_script_id: None,
                project: None,
                target_summary: None,
                detail_preview: None,
                duration_ms: None,
                parallel_group: None,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let truncated = calls.len() > 64;
    calls.truncate(64);
    Ok(Some(TurnActivity {
        started_ms,
        ended_ms,
        calls,
        truncated,
        scripts: Vec::new(),
        pending_approval: None,
    }))
}

fn transcript(db: &Connection, scope: Scope, page: Page) -> Result<WorkerChat> {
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
    if !db.query_row(
        "SELECT (?2=0 OR EXISTS(SELECT 1 FROM worker_chat_messages WHERE attempt_id=?1 AND seq=?2))
            AND (?3=0 OR EXISTS(SELECT 1 FROM worker_runs WHERE attempt_id=?1 AND generation=?3))",
        params![aid, page.after_message, page.after_reply],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(Error::Invalid);
    }
    chat.chat_state = state(db, aid)?;
    if scope.current.as_deref() == Some(aid) && user_controls_installed(db)? {
        if native_models(db, aid)? {
            chat.selection = effective_selection(db, aid)?
                .map(|raw| serde_json::from_str(&raw).map_err(|_| Error::Store))
                .transpose()?;
        }
        chat.user_control = db.query_row(
            "SELECT w.state,k.safe,k.intent,k.permission_id IS NULL AND k.checkpoint IS NULL,
               u.attempt_id IS NOT NULL,
               s.phase='build' AND s.resume_required=0,
               NOT EXISTS(SELECT 1 FROM worker_runs r WHERE r.attempt_id=w.attempt_id AND r.reaped=0),
               EXISTS(SELECT 1 FROM worker_leader_notices n WHERE n.attempt_id=w.attempt_id AND n.kind='worker_help_requested')
             FROM lifecycle_worker_attempts w JOIN worker_control k USING(attempt_id)
             JOIN lifecycle_state s USING(build_id)
             LEFT JOIN worker_user_pauses u USING(attempt_id) WHERE w.attempt_id=?",
            [aid],
            |r| {
                let state: String = r.get(0)?;
                let idle = r.get::<_, Option<String>>(2)?.is_none();
                let paused: bool = r.get(4)?;
                let build: bool = r.get(5)?;
                Ok(UserControl {
                    can_stop: build && idle && !paused
                        && matches!(state.as_str(), "prepared" | "starting" | "running"),
                    can_resume: build && idle && paused && r.get::<_, bool>(1)?
                        && r.get::<_, bool>(3)? && r.get::<_, bool>(6)?
                        && matches!(state.as_str(), "paused" | "interrupted"),
                    can_request_help: build && !r.get::<_, bool>(7)? && matches!(state.as_str(),
                        "paused" | "interrupted" | "failed" | "needs_attention"),
                    help_requested: r.get(7)?,
                    state: if paused {
                        match state.as_str() {
                            "pausing" => "stopping",
                            "needs_attention" | "interrupted" if !r.get::<_, bool>(6)? => "stop_unconfirmed",
                            _ => "stopped",
                        }.into()
                    } else { "available".into() },
                })
            },
        ).optional()?;
    }
    chat.can_send = match scope.gate(db, aid, chat.chat_state.as_deref(), false) {
        Ok(()) => true,
        Err(Error::Stale | Error::Full | Error::Closed) => false,
        Err(err) => return Err(err),
    };
    let mut messages = db.prepare(
        "SELECT m.seq,m.attempt_id,m.request_id,m.text,m.status,r.generation,m.operation_id IS NOT NULL,s.selection
         FROM worker_chat_messages m LEFT JOIN worker_runs r USING(operation_id,attempt_id)
         LEFT JOIN worker_message_models s USING(seq)
         WHERE m.attempt_id=? AND m.seq>? ORDER BY m.seq LIMIT ?",
    )?;
    chat.messages = messages
        .query_map(params![aid, page.after_message, page.limit + 1], message)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // Only WorkerEvent::Text reaches r.output. No launch payload, permission
    // proof, journal metadata, adapter frame or provider diagnostic is returned.
    // Do not join through the latest binding: a newer reply must never
    // relabel an older one. Standalone v13/v14 readers have no native ledger.
    let native = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table'
         AND name='worker_native_dispatches')",
        [],
        |r| r.get::<_, bool>(0),
    )?;
    let origin = if native {
        "(SELECT d.origin FROM worker_native_dispatches d
          WHERE d.operation_id=r.operation_id AND d.attempt_id=r.attempt_id
            AND d.generation=r.generation AND r.dispatch='dispatched' AND m.seq IS NOT NULL)"
    } else {
        "NULL"
    };
    let mut replies = db.prepare(&format!(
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
    ))?;
    chat.replies = replies
        .query_map(params![aid, page.after_reply, page.limit + 1], |row| {
            let running = row.get::<_, bool>(3)?;
            let error_code = match row.get::<_, Option<String>>(4)? {
                Some(value) => Some(code(value)),
                None if !running && !row.get::<_, bool>(5)? => Some("reap_unconfirmed"),
                None if !running && row.get::<_, String>(6)? == "unknown" => {
                    Some("dispatch_uncertain")
                }
                None => None,
            };
            let context_origin = match row.get::<_, Option<String>>(7)?.as_deref() {
                Some("native_resume") => Some("native_resume"),
                Some("transcript_rebuild") => Some("transcript_rebuild"),
                _ => None,
            };
            Ok(WorkerReply {
                context_origin,
                generation: counter(row.get(0)?)?,
                operation_id: row.get(10)?,
                message_sequence: row.get::<_, Option<u64>>(1)?.map(counter).transpose()?,
                text: row.get(2)?,
                running,
                error_code,
                activity: None,
                model_change: selection_column(row, 8)?
                    .zip(selection_column(row, 9)?)
                    .filter(|(from, to)| from.configuration != to.configuration)
                    .map(|(from, to)| ModelChange { from, to }),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    chat.next_message_cursor = next(&mut chat.messages, page.limit, |m| m.sequence);
    chat.next_reply_cursor = next(&mut chat.replies, page.limit, |r| r.generation);
    if !chat.replies.is_empty() && db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='worker_activity_tools')",
        [],
        |row| row.get::<_, bool>(0),
    )? {
        for reply in &mut chat.replies {
            reply.activity = activity(db, aid, reply.generation, reply.running)?;
        }
    }
    Ok(chat)
}

fn user_controls_installed(db: &Connection) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='worker_user_pauses')",
        [],
        |r| r.get(0),
    )
}

fn native_models(db: &Connection, aid: &str) -> rusqlite::Result<bool> {
    let installed = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table'
         AND name='worker_native_dispatches')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if !installed {
        return Ok(false);
    }
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM worker_native_dispatches d JOIN worker_runs r USING(operation_id)
         WHERE d.attempt_id=? AND r.dispatch='dispatched')",
        [aid], |row| row.get(0),
    )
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
    transaction(root, false, move |db| {
        let scope = Scope::lookup(db, mid, &sid, page.attempt_id.as_deref())?;
        transcript(db, scope, page)
    })
    .await
}

pub(super) async fn read_handoff(
    root: PathBuf,
    mid: String,
    sid: String,
    attempt: String,
) -> Result<HandoffReceipt> {
    transaction(root, false, move |db| {
        let scope = Scope::lookup(db, mid, &sid, Some(&attempt))?;
        let assignment = crate::worker_execution::handoff::read(db, &attempt)?;
        let handoff = if let Some(assignment) = assignment {
            let spec = assignment.specification;
            let slice = assignment.slice;
            if spec.mission_id != scope.mission
                || slice.id != sid
                || slice.project_id != scope.slice.project_id
            {
                return Err(Error::Store);
            }
            let references = crate::builds::reference_delivery::approved(
                db,
                &scope.build,
                &spec,
                Some(&slice.project_id),
            )?;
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
        Ok(HandoffReceipt {
            mission_id: scope.mission,
            build_id: scope.build,
            slice_id: sid,
            attempt_id: attempt,
            handoff,
        })
    })
    .await
}
