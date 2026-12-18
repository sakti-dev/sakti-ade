//! Durable public receipts for calls made through the Host's toolkit gateway.
use rusqlite::{Connection, OptionalExtension, Result, params};
use sakti_protocol::{SubagentRun, ToolActivity, ToolKind, ToolStatus, TurnActivity};
use std::time::{SystemTime, UNIX_EPOCH};

const DISPLAY_LIMIT: usize = 64;
const SCHEMA: &str = include_str!("../../sql/migrations/startup-conversation-activity.sql");

#[derive(Clone, Copy)]
pub(crate) enum Scope {
    Plan,
    Specify,
}

impl Scope {
    fn key(self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::Specify => "specify",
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
    c.execute_batch(SCHEMA)?;
    c.prepare(
        "SELECT scope,turn_id,ordinal,name,started_ms,ended_ms,failed FROM conversation_tool_calls",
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
    c.query_row(
        "INSERT INTO conversation_tool_calls(scope,turn_id,ordinal,name,started_ms)
         SELECT ?1,?2,next,?3,?4 FROM (
             SELECT coalesce(max(ordinal),0)+1 AS next FROM conversation_tool_calls
             WHERE scope=?1 AND turn_id=?2
         ) WHERE next<=?5 RETURNING ordinal",
        params![scope.key(), id, name, started, DISPLAY_LIMIT + 1],
        |row| row.get(0),
    )
    .optional()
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
        "SELECT ordinal,name,failed,started_ms,ended_ms FROM conversation_tool_calls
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
        });
        if activity.calls.len() == DISPLAY_LIMIT {
            activity.truncated = true;
            break;
        }
        let ordinal = row.get(0)?;
        let name: String = row.get(1)?;
        activity.calls.push(ToolActivity {
            ordinal,
            kind: ToolKind::Other,
            explore_run: if matches!(name.as_str(), "explore" | "delegate_subagent") {
                subagent(c, scope, id, ordinal)?
            } else {
                None
            },
            name: Some(name),
            path: None,
            status: match row.get(2)? {
                Some(false) => ToolStatus::Completed,
                Some(true) => ToolStatus::Failed,
                None if running => ToolStatus::Running,
                None => ToolStatus::Interrupted,
            },
        });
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
