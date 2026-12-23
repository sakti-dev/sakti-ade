//! Shared turn and tool activity: durable public receipts for calls made through
//! the Host's toolkit gateway.
//!
//! Worker-specific execution records stay in `workers::execution::activity`.
#[cfg(test)]
use super::codemode;
use reylo::sqlx::{self, SqliteConnection};
use sakti_protocol::{
    ApprovalStatus, CodemodeScriptStatus, CodemodeScriptSummary, ConversationScope,
    PendingApprovalCard, SubagentRun, ToolActivity, ToolKind, ToolStatus, TurnActivity,
};
use std::time::{SystemTime, UNIX_EPOCH};

#[rustfmt::skip]
#[allow(dead_code, unused_imports, reason = "Service fixtures mount only a subset of these queries")]
#[allow(clippy::clone_on_copy, reason = "Reylo 0.13 clones borrowed query parameters")]
#[path = "queries.rs"]
pub(crate) mod queries;

const DISPLAY_LIMIT: usize = 64;
#[cfg(test)]
const SCHEMA: &str = include_str!("../../../tests/fixtures/schema/conversation-activity.sql");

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

#[cfg(test)]
pub(crate) async fn install_sqlx(db: &mut SqliteConnection) -> sqlx::Result<()> {
    sqlx::raw_sql(SCHEMA).execute(&mut *db).await?;
    sqlx::query(
        "SELECT scope,turn_id,ordinal,name,started_ms,ended_ms,failed,kind,path,parent_script_id,
                project,target_summary,detail_preview,duration_ms,parallel_group,pending_approval
         FROM conversation_tool_calls LIMIT 0",
    )
    .fetch_optional(&mut *db)
    .await?;
    sqlx::raw_sql(include_str!("../../../tests/fixtures/schema/subagents.sql"))
        .execute(&mut *db)
        .await?;
    sqlx::query(
        "SELECT id,parent_scope,parent_id,parent_ordinal,preset,arguments,title,task,reply,status,started_ms,ended_ms,result_json
         FROM subagent_runs LIMIT 0",
    )
    .fetch_optional(&mut *db)
    .await?;
    let ended_ms = i64::try_from(now()).map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
    sqlx::query(
        "UPDATE subagent_runs SET status='interrupted',ended_ms=max(started_ms,?1) WHERE status='running'",
    )
    .bind(ended_ms)
    .execute(db)
    .await?;
    Ok(())
}

#[cfg(test)]
const INSTALLED: &str = "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='conversation_tool_calls' AND type='table')";

#[cfg(test)]
pub(crate) async fn installed_sqlx(db: &mut SqliteConnection) -> sqlx::Result<bool> {
    sqlx::query_scalar(INSTALLED).fetch_one(db).await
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

pub(crate) async fn start_child(
    db: &mut SqliteConnection,
    scope: Scope,
    id: &str,
    name: &str,
    started: u64,
    meta: ChildCallMeta<'_>,
) -> sqlx::Result<Option<u32>> {
    let row = queries::start_child::Query {
        scope: scope.key(),
        turn_id: id,
        name,
        started_ms: i64::try_from(started).map_err(|error| sqlx::Error::Encode(Box::new(error)))?,
        kind: Some(meta.kind.as_str()),
        path: meta.path,
        parent_script_id: meta.parent_script_id,
        project: meta.project,
        target_summary: meta.target_summary,
        detail_preview: meta.detail_preview,
        parallel_group: meta.parallel_group,
        limit: (DISPLAY_LIMIT + 1) as i64,
    }
    .run(db)
    .await?;
    row.map(|row| u32::try_from(row.ordinal).map_err(|error| sqlx::Error::Decode(Box::new(error))))
        .transpose()
}

pub(crate) async fn settle_child(
    db: &mut SqliteConnection,
    scope: Scope,
    id: &str,
    ordinal: u32,
    failed: bool,
    duration_ms: u64,
    detail_preview: Option<&str>,
) -> sqlx::Result<()> {
    queries::settle_child::Query {
        scope: scope.key(),
        turn_id: id,
        ordinal: i64::from(ordinal),
        failed: Some(i64::from(failed)),
        duration_ms: Some(
            i64::try_from(duration_ms).map_err(|error| sqlx::Error::Encode(Box::new(error)))?,
        ),
        detail_preview,
    }
    .run(db)
    .await?;
    Ok(())
}

pub(crate) async fn settle(
    db: &mut SqliteConnection,
    scope: Scope,
    id: &str,
    ordinal: u32,
    failed: bool,
) -> sqlx::Result<()> {
    queries::settle_tool::Query {
        scope: scope.key(),
        turn_id: id,
        ordinal: i64::from(ordinal),
        failed: Some(i64::from(failed)),
    }
    .run(db)
    .await?;
    Ok(())
}

pub(crate) async fn finish_sqlx(
    db: &mut SqliteConnection,
    scope: Scope,
    id: &str,
) -> sqlx::Result<()> {
    #[cfg(test)]
    if !installed_sqlx(&mut *db).await? {
        return Ok(());
    }
    sqlx::query(
        "UPDATE conversation_tool_calls SET ended_ms=max(started_ms,?3)
         WHERE scope=?1 AND turn_id=?2 AND ended_ms IS NULL",
    )
    .bind(scope.key())
    .bind(id)
    .bind(i64::try_from(now()).map_err(|error| sqlx::Error::Encode(Box::new(error)))?)
    .execute(db)
    .await?;
    Ok(())
}

async fn subagent_model(
    db: &mut SqliteConnection,
    id: &str,
) -> sqlx::Result<(Option<String>, Option<String>)> {
    #[cfg(test)]
    if !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='subagent_assignments')",
    )
    .fetch_one(&mut *db)
    .await?
    {
        return Ok((None, None));
    }
    Ok(sqlx::query_as(
        "SELECT json_extract(selection_json,'$.configuration.agent_id'),
                json_extract(selection_json,'$.configuration.model')
         FROM subagent_assignments WHERE child_id=?",
    )
    .bind(id)
    .fetch_optional(db)
    .await?
    .unwrap_or_default())
}

pub(crate) async fn read_sqlx(
    db: &mut SqliteConnection,
    scope: Scope,
    id: &str,
    running: bool,
) -> sqlx::Result<Option<TurnActivity>> {
    let scope = scope.key();
    let rows = queries::list_tool_activity::Query {
        scope,
        turn_id: id,
        limit: (DISPLAY_LIMIT + 1) as i64,
    }
    .run(&mut *db)
    .await?;
    let mut activity = rows
        .first()
        .map(|row| {
            Ok::<_, sqlx::Error>(TurnActivity {
                started_ms: number(row.started_ms)?,
                ended_ms: row.ended_ms.map(number).transpose()?,
                calls: Vec::with_capacity(rows.len().min(DISPLAY_LIMIT)),
                truncated: rows.len() > DISPLAY_LIMIT,
                scripts: Vec::new(),
                pending_approval: None,
            })
        })
        .transpose()?;
    if let Some(turn) = &mut activity {
        for row in rows.into_iter().take(DISPLAY_LIMIT) {
            let explore_run = if matches!(
                row.name.as_str(),
                "explore" | "delegate_subagent" | "subagent" | "subagent.run"
            ) {
                let query = queries::get_activity_subagent::Query {
                    parent_scope: scope,
                    parent_id: id,
                    parent_ordinal: row.ordinal,
                };
                if let Some(row) = query.run(&mut *db).await? {
                    let (provider, model) = subagent_model(db, &row.id).await?;
                    Some(SubagentRun {
                        id: row.id,
                        preset: row.preset,
                        provider,
                        model,
                        title: row.title,
                        task: row.task,
                        reply: row.reply,
                        status: match row.status.as_str() {
                            "running" => ToolStatus::Running,
                            "completed" => ToolStatus::Completed,
                            "failed" => ToolStatus::Failed,
                            _ => ToolStatus::Interrupted,
                        },
                        started_ms: number(row.started_ms)?,
                        ended_ms: row.ended_ms.map(number).transpose()?,
                    })
                } else {
                    None
                }
            } else {
                None
            };
            turn.calls.push(ToolActivity {
                ordinal: number(row.ordinal)?,
                kind: match row.kind.as_deref() {
                    Some("read") => ToolKind::Read,
                    Some("edit") => ToolKind::Edit,
                    Some("write") => ToolKind::Write,
                    Some("search") => ToolKind::Search,
                    Some("command") => ToolKind::Command,
                    Some("other") | None => ToolKind::Other,
                    _ => return Err(sqlx::Error::Protocol("Invalid tool activity kind".into())),
                },
                explore_run,
                name: Some(row.name),
                path: row.path,
                parent_script_id: row.parent_script_id,
                project: row.project,
                target_summary: row.target_summary,
                detail_preview: row.detail_preview,
                duration_ms: row.duration_ms.map(number).transpose()?,
                parallel_group: row.parallel_group,
                status: match row.failed {
                    Some(0) => ToolStatus::Completed,
                    Some(_) => ToolStatus::Failed,
                    None if running && row.pending_approval.is_some_and(|value| value != 0) => {
                        ToolStatus::PendingApproval
                    }
                    None if running => ToolStatus::Running,
                    None => ToolStatus::Interrupted,
                },
            });
        }
    }
    #[cfg(test)]
    if !codemode::installed_sqlx(&mut *db).await? {
        return Ok(activity);
    }
    let scripts = queries::list_turn_scripts::Query { scope, turn_id: id }
        .run(&mut *db)
        .await?
        .into_iter()
        .map(|row| {
            Ok(CodemodeScriptSummary {
                script_id: row.script_id,
                label: None,
                line_count: number(row.line_count)?,
                status: CodemodeScriptStatus::parse(&row.status)
                    .ok_or_else(|| sqlx::Error::Protocol("Invalid script status".into()))?,
                duration_ms: row.duration_ms.map(number).transpose()?,
                code: row.code,
                console_output: row.console_output,
                return_preview: row.return_preview,
                error_message: row.error_message,
                error_line: row.error_line.map(number).transpose()?,
                paused_line: row.paused_line.map(number).transpose()?,
                overflow_artifact_id: row.overflow_artifact_id,
            })
        })
        .collect::<sqlx::Result<Vec<_>>>()?;
    let approval = queries::get_turn_approval::Query { scope, turn_id: id }
        .run(&mut *db)
        .await?
        .map(|row| {
            Ok::<_, sqlx::Error>(PendingApprovalCard {
                approval_id: row.approval_id,
                scope: ConversationScope::parse(&row.scope)
                    .ok_or_else(|| sqlx::Error::Protocol("Invalid approval scope".into()))?,
                conversation_id: row.conversation_id,
                turn_id: row.turn_id,
                script_id: row.script_id,
                tool_name: row.tool_name,
                title: row.title,
                summary: row.summary,
                project: row.project,
                command: row.command,
                cwd: row.cwd,
                path: row.path,
                diff_preview: row.diff_preview,
                paused_line: row.paused_line.map(number).transpose()?,
                current_mode: row.current_mode,
                can_switch_mode: row.can_switch_mode != 0,
                can_approve_for_session: false,
                status: ApprovalStatus::Pending,
                created_ms: number(row.created_ms)?,
            })
        })
        .transpose()?;
    if !scripts.is_empty() || approval.is_some() {
        let window = queries::get_script_window::Query { scope, turn_id: id }
            .run(db)
            .await?;
        let first = window
            .started_ms
            .map(number)
            .transpose()?
            .or_else(|| approval.as_ref().map(|card| card.created_ms))
            .ok_or(sqlx::Error::RowNotFound)?;
        let last = window.ended_ms.map(number).transpose()?;
        merge_scripts(&mut activity, first, last, scripts, approval);
    }
    Ok(activity)
}

fn number<T>(value: i64) -> sqlx::Result<T>
where
    T: TryFrom<i64, Error = std::num::TryFromIntError>,
{
    T::try_from(value).map_err(|error| sqlx::Error::Decode(Box::new(error)))
}

fn merge_scripts(
    activity: &mut Option<TurnActivity>,
    first: u64,
    last: Option<u64>,
    scripts: Vec<CodemodeScriptSummary>,
    approval: Option<PendingApprovalCard>,
) {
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
