//! SQLx operations that run on the broker's existing approval transaction.
use super::{approval_status, integer};
use reylo::sqlx::{self, SqliteConnection};
use sakti_protocol::{ApprovalDecisionRequest, ApprovalStatus, PendingApprovalCard};

pub(crate) struct StoredApproval {
    pub(crate) scope: String,
    pub(crate) turn_id: String,
    pub(crate) script_id: String,
    pub(crate) can_switch_mode: bool,
    pub(crate) status: ApprovalStatus,
}

pub(crate) async fn get(
    db: &mut SqliteConnection,
    id: &str,
) -> sqlx::Result<Option<StoredApproval>> {
    let row: Option<(String, String, String, bool, String)> = sqlx::query_as(
        "SELECT scope, turn_id, script_id, can_switch_mode, status
         FROM codemode_pending_approvals WHERE approval_id=?",
    )
    .bind(id)
    .fetch_optional(db)
    .await?;
    row.map(|(scope, turn_id, script_id, can_switch_mode, status)| {
        Ok(StoredApproval {
            scope,
            turn_id,
            script_id,
            can_switch_mode,
            status: ApprovalStatus::parse(&status)
                .ok_or_else(|| sqlx::Error::Protocol("Invalid approval status".into()))?,
        })
    })
    .transpose()
}

pub(crate) async fn offer(
    db: &mut SqliteConnection,
    card: &PendingApprovalCard,
    ordinal: u32,
) -> sqlx::Result<bool> {
    if card.status != ApprovalStatus::Pending {
        return Err(sqlx::Error::Protocol("Expected a pending approval".into()));
    }
    sqlx::query(
        "INSERT INTO codemode_pending_approvals (
             approval_id,scope,conversation_id,turn_id,script_id,tool_name,title,summary,
             project,command,cwd,path,diff_preview,paused_line,current_mode,can_switch_mode,status,created_ms
         ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,'pending',?)",
    )
    .bind(&card.approval_id)
    .bind(card.scope.as_str())
    .bind(&card.conversation_id)
    .bind(&card.turn_id)
    .bind(&card.script_id)
    .bind(&card.tool_name)
    .bind(&card.title)
    .bind(&card.summary)
    .bind(&card.project)
    .bind(&card.command)
    .bind(&card.cwd)
    .bind(&card.path)
    .bind(&card.diff_preview)
    .bind(card.paused_line)
    .bind(&card.current_mode)
    .bind(card.can_switch_mode)
    .bind(integer(card.created_ms)?)
    .execute(&mut *db)
    .await?;
    let paused = sqlx::query(
        "UPDATE codemode_runs SET paused_line=? WHERE script_id=? AND status='running'",
    )
    .bind(card.paused_line)
    .bind(&card.script_id)
    .execute(&mut *db)
    .await?
    .rows_affected();
    if paused != 1 {
        return Ok(false);
    }
    set_pending(db, card.scope.as_str(), &card.turn_id, ordinal, true).await?;
    Ok(true)
}

pub(crate) async fn set_pending(
    db: &mut SqliteConnection,
    scope: &str,
    turn: &str,
    ordinal: u32,
    pending: bool,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE conversation_tool_calls SET pending_approval=?
         WHERE scope=? AND turn_id=? AND ordinal=? AND failed IS NULL AND ended_ms IS NULL",
    )
    .bind(pending)
    .bind(scope)
    .bind(turn)
    .bind(ordinal)
    .execute(db)
    .await?;
    Ok(())
}

pub(crate) async fn clear_pause(db: &mut SqliteConnection, script: &str) -> sqlx::Result<()> {
    sqlx::query("UPDATE codemode_runs SET paused_line=NULL WHERE script_id=?")
        .bind(script)
        .execute(db)
        .await?;
    Ok(())
}

pub(crate) async fn interrupt(
    db: &mut SqliteConnection,
    id: &str,
    now_ms: u64,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE codemode_pending_approvals SET status='interrupted',resolved_ms=max(created_ms,?)
         WHERE approval_id=? AND status='pending'",
    )
    .bind(integer(now_ms)?)
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}

pub(crate) async fn resolve(
    db: &mut SqliteConnection,
    id: &str,
    request: &ApprovalDecisionRequest,
    now_ms: u64,
) -> sqlx::Result<Option<ApprovalStatus>> {
    let status = approval_status(request)
        .ok_or_else(|| sqlx::Error::Protocol("Invalid approval decision".into()))?;
    let updated = sqlx::query(super::RESOLVE_APPROVAL)
        .bind(id)
        .bind(status.as_str())
        .bind(&request.note)
        .bind(&request.mode)
        .bind(integer(now_ms)?)
        .execute(db)
        .await?;
    Ok((updated.rows_affected() == 1).then_some(status))
}
