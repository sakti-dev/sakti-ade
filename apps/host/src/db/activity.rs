//! Durable public receipts for calls made through the Host's toolkit gateway.
use super::codemode;
use rusqlite::{Connection, OptionalExtension, Result, params};
use sakti_protocol::{
    ConversationScope, SubagentRun, ToolActivity, ToolKind, ToolStatus, TurnActivity,
};
use std::time::{SystemTime, UNIX_EPOCH};

const DISPLAY_LIMIT: usize = 64;
const SCHEMA: &str = include_str!("../../sql/migrations/startup-conversation-activity.sql");

#[derive(Clone, Copy)]
pub(crate) enum Scope {
    Plan,
    Onboarding,
    Specify,
    Worker,
    Verify,
    Subagent,
}

impl Scope {
    pub(crate) fn key(self) -> &'static str {
        self.to_protocol().as_str()
    }

    pub(crate) fn from_protocol(scope: ConversationScope) -> Self {
        match scope {
            ConversationScope::Plan => Self::Plan,
            ConversationScope::Onboarding => Self::Onboarding,
            ConversationScope::Specify => Self::Specify,
            ConversationScope::Worker => Self::Worker,
            ConversationScope::Verify => Self::Verify,
            ConversationScope::Subagent => Self::Subagent,
        }
    }

    pub(crate) fn to_protocol(self) -> ConversationScope {
        match self {
            Self::Plan => ConversationScope::Plan,
            Self::Onboarding => ConversationScope::Onboarding,
            Self::Specify => ConversationScope::Specify,
            Self::Worker => ConversationScope::Worker,
            Self::Verify => ConversationScope::Verify,
            Self::Subagent => ConversationScope::Subagent,
        }
    }
}

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|time| u64::try_from(time.as_millis()).ok())
        .unwrap_or(0)
}

pub(crate) fn install(c: &Connection) -> Result<()> {
    if c.is_autocommit() {
        let tx = c.unchecked_transaction()?;
        install_inner(&tx)?;
        return tx.commit();
    }
    install_inner(c)
}

fn install_inner(c: &Connection) -> Result<()> {
    let legacy: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='conversation_tool_calls'
         AND (instr(sql,?1)=0 OR instr(sql,'parent_script_id')=0))",
        ["'onboarding'"],
        |row| row.get(0),
    )?;
    if legacy {
        c.execute_batch(
            "ALTER TABLE conversation_tool_calls RENAME TO old_conversation_tool_calls",
        )?;
    }
    c.execute_batch(SCHEMA)?;
    if legacy {
        c.execute_batch(
            "INSERT INTO conversation_tool_calls(scope,turn_id,ordinal,name,started_ms,ended_ms,failed)
             SELECT scope,turn_id,ordinal,name,started_ms,ended_ms,failed FROM old_conversation_tool_calls;
             DROP TABLE old_conversation_tool_calls;",
        )?;
    }
    c.prepare(
        "SELECT scope,turn_id,ordinal,name,started_ms,ended_ms,failed,kind,path,parent_script_id,
                project,target_summary,detail_preview,duration_ms,parallel_group,pending_approval
         FROM conversation_tool_calls",
    )?;
    c.execute_batch(include_str!("../../sql/migrations/startup-subagents.sql"))?;
    c.prepare(
        "SELECT id,parent_scope,parent_id,parent_ordinal,preset,arguments,title,task,reply,status,started_ms,ended_ms,result_json
         FROM subagent_runs",
    )?;
    c.execute("UPDATE subagent_runs SET status='interrupted',ended_ms=max(started_ms,?1) WHERE status='running'", [now()])?;
    Ok(())
}

pub(crate) fn installed(c: &Connection) -> Result<bool> {
    c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='conversation_tool_calls' AND type='table')",
        [],
        |row| row.get(0),
    )
}

pub(crate) fn start(
    c: &Connection,
    scope: Scope,
    id: &str,
    name: &str,
    started: u64,
) -> Result<Option<u32>> {
    start_call(c, scope, id, name, started, None)
}

pub(crate) struct ChildCallMeta<'a> {
    pub(crate) kind: ToolKind,
    pub(crate) path: Option<&'a str>,
    pub(crate) parent_script_id: Option<&'a str>,
    pub(crate) project: Option<&'a str>,
    pub(crate) target_summary: Option<&'a str>,
    pub(crate) detail_preview: Option<&'a str>,
    pub(crate) parallel_group: Option<&'a str>,
}

pub(crate) fn start_child(
    c: &Connection,
    scope: Scope,
    id: &str,
    name: &str,
    started: u64,
    meta: ChildCallMeta<'_>,
) -> Result<Option<u32>> {
    start_call(c, scope, id, name, started, Some(meta))
}

fn start_call(
    c: &Connection,
    scope: Scope,
    id: &str,
    name: &str,
    started: u64,
    meta: Option<ChildCallMeta<'_>>,
) -> Result<Option<u32>> {
    let meta = meta.as_ref();
    c.query_row(
        "INSERT INTO conversation_tool_calls(scope,turn_id,ordinal,name,started_ms,kind,path,
             parent_script_id,project,target_summary,detail_preview,parallel_group)
         SELECT ?1,?2,next,?3,?4,?6,?7,?8,?9,?10,?11,?12 FROM (
             SELECT coalesce(max(ordinal),0)+1 AS next FROM conversation_tool_calls
             WHERE scope=?1 AND turn_id=?2
         ) WHERE next<=?5 RETURNING ordinal",
        params![
            scope.key(),
            id,
            name,
            started,
            DISPLAY_LIMIT + 1,
            meta.map(|m| m.kind.as_str()),
            meta.and_then(|m| m.path),
            meta.and_then(|m| m.parent_script_id),
            meta.and_then(|m| m.project),
            meta.and_then(|m| m.target_summary),
            meta.and_then(|m| m.detail_preview),
            meta.and_then(|m| m.parallel_group),
        ],
        |row| row.get(0),
    )
    .optional()
}

pub(crate) fn set_pending_approval(
    c: &Connection,
    scope: Scope,
    id: &str,
    ordinal: u32,
    pending: bool,
) -> Result<()> {
    c.execute(
        "UPDATE conversation_tool_calls SET pending_approval=?4
         WHERE scope=?1 AND turn_id=?2 AND ordinal=?3 AND failed IS NULL AND ended_ms IS NULL",
        params![scope.key(), id, ordinal, pending],
    )?;
    Ok(())
}

pub(crate) fn settle_child(
    c: &Connection,
    scope: Scope,
    id: &str,
    ordinal: u32,
    failed: bool,
    duration_ms: Option<u64>,
    detail_preview: Option<&str>,
) -> Result<()> {
    c.execute(
        "UPDATE conversation_tool_calls SET failed=?4,duration_ms=?5,
             detail_preview=coalesce(?6,detail_preview),pending_approval=NULL
         WHERE scope=?1 AND turn_id=?2 AND ordinal=?3 AND failed IS NULL AND ended_ms IS NULL",
        params![
            scope.key(),
            id,
            ordinal,
            failed,
            duration_ms,
            detail_preview
        ],
    )?;
    Ok(())
}

pub(crate) fn settle(
    c: &Connection,
    scope: Scope,
    id: &str,
    ordinal: u32,
    failed: bool,
) -> Result<()> {
    c.execute(
        "UPDATE conversation_tool_calls SET failed=?4
         WHERE scope=?1 AND turn_id=?2 AND ordinal=?3 AND failed IS NULL AND ended_ms IS NULL",
        params![scope.key(), id, ordinal, failed],
    )?;
    Ok(())
}

pub(crate) fn finish(c: &Connection, scope: Scope, id: &str) -> Result<()> {
    if installed(c)? {
        c.execute(
            "UPDATE conversation_tool_calls SET ended_ms=max(started_ms,?3)
             WHERE scope=?1 AND turn_id=?2 AND ended_ms IS NULL",
            params![scope.key(), id, now()],
        )?;
    }
    Ok(())
}

pub(crate) fn read(
    c: &Connection,
    scope: Scope,
    id: &str,
    running: bool,
) -> Result<Option<TurnActivity>> {
    let mut query = c.prepare_cached(
        "SELECT ordinal,name,failed,started_ms,ended_ms,kind,path,parent_script_id,project,
                target_summary,detail_preview,duration_ms,parallel_group,pending_approval
         FROM conversation_tool_calls
         WHERE scope=?1 AND turn_id=?2 ORDER BY ordinal LIMIT ?3",
    )?;
    let mut rows = query.query(params![scope.key(), id, DISPLAY_LIMIT + 1])?;
    let mut activity = None;
    while let Some(row) = rows.next()? {
        let started_ms = row.get(3)?;
        let ended_ms = row.get(4)?;
        let activity = activity.get_or_insert_with(|| TurnActivity {
            started_ms,
            ended_ms,
            calls: Vec::new(),
            truncated: false,
            scripts: Vec::new(),
            pending_approval: None,
        });
        if activity.calls.len() == DISPLAY_LIMIT {
            activity.truncated = true;
            break;
        }
        let ordinal = row.get(0)?;
        let name: String = row.get(1)?;
        activity.calls.push(ToolActivity {
            ordinal,
            kind: match row.get::<_, Option<String>>(5)?.as_deref() {
                Some("read") => ToolKind::Read,
                Some("edit") => ToolKind::Edit,
                Some("write") => ToolKind::Write,
                Some("search") => ToolKind::Search,
                Some("command") => ToolKind::Command,
                Some("other") | None => ToolKind::Other,
                _ => return Err(rusqlite::Error::InvalidQuery),
            },
            explore_run: if matches!(
                name.as_str(),
                "explore" | "delegate_subagent" | "subagent" | "subagent.run"
            ) {
                subagent(c, scope, id, ordinal)?
            } else {
                None
            },
            name: Some(name),
            path: row.get(6)?,
            parent_script_id: row.get(7)?,
            project: row.get(8)?,
            target_summary: row.get(9)?,
            detail_preview: row.get(10)?,
            duration_ms: row.get(11)?,
            parallel_group: row.get(12)?,
            status: match row.get(2)? {
                Some(false) => ToolStatus::Completed,
                Some(true) => ToolStatus::Failed,
                None if running && row.get::<_, Option<bool>>(13)? == Some(true) => {
                    ToolStatus::PendingApproval
                }
                None if running => ToolStatus::Running,
                None => ToolStatus::Interrupted,
            },
        });
    }
    if codemode::installed(c)? {
        let scripts = codemode::list_runs_for_turn(c, scope, id)?;
        let approval = codemode::active_pending_approval_for_turn(c, scope, id)?;
        if !scripts.is_empty() || approval.is_some() {
            // A script can produce console output or pause without emitting a child call.
            let (first, last) = codemode::turn_window(c, scope, id)?;
            let first = first
                .or_else(|| approval.as_ref().map(|a| a.created_ms))
                .ok_or(rusqlite::Error::InvalidQuery)?;
            let turn = activity.get_or_insert_with(|| TurnActivity {
                started_ms: first,
                ended_ms: last,
                calls: Vec::new(),
                truncated: false,
                scripts: Vec::new(),
                pending_approval: None,
            });
            turn.started_ms = turn.started_ms.min(first);
            turn.ended_ms = turn.ended_ms.zip(last).map(|(a, b)| a.max(b));
            if approval.is_some() {
                turn.ended_ms = None;
            }
            turn.scripts = scripts;
            turn.pending_approval = approval;
        }
    }
    Ok(activity)
}

fn subagent(
    c: &Connection,
    scope: Scope,
    parent: &str,
    ordinal: u32,
) -> Result<Option<SubagentRun>> {
    c.query_row(
        "SELECT id,preset,title,task,reply,status,started_ms,ended_ms FROM subagent_runs
         WHERE parent_scope=?1 AND parent_id=?2 AND parent_ordinal=?3",
        params![scope.key(), parent, ordinal],
        |r| {
            Ok(SubagentRun {
                id: r.get(0)?,
                preset: r.get(1)?,
                title: r.get(2)?,
                task: r.get(3)?,
                reply: r.get(4)?,
                status: match r.get::<_, String>(5)?.as_str() {
                    "running" => ToolStatus::Running,
                    "completed" => ToolStatus::Completed,
                    "failed" => ToolStatus::Failed,
                    _ => ToolStatus::Interrupted,
                },
                started_ms: r.get(6)?,
                ended_ms: r.get(7)?,
            })
        },
    )
    .optional()
}
