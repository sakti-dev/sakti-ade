//! Code Mode's durable receipts and conversation-local scratch state.
use super::activity::{self, Scope};
use rusqlite::{
    Connection, Error, OptionalExtension, Result, Row, Transaction, params, types::Type,
};
use sakti_protocol::{
    ApprovalDecision, ApprovalDecisionRequest, ApprovalStatus, CodemodeOverflowSlice,
    CodemodeScriptStatus, CodemodeScriptSummary, ConversationScope, PendingApprovalCard,
};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

#[path = "codemode/bash_output.rs"]
pub(crate) mod bash_output;

const SCHEMA: &str = include_str!("../../sql/migrations/startup-codemode.sql");

/// Startup only, under the exclusive Host lock, before dispatch.
pub(crate) fn install(c: &Connection) -> Result<()> {
    if c.is_autocommit() {
        let tx = c.unchecked_transaction()?;
        install_inner(&tx)?;
        return tx.commit();
    }
    install_inner(c)
}

fn install_inner(c: &Connection) -> Result<()> {
    c.execute_batch(SCHEMA)?;
    bash_output::install(c)?;
    for sql in [
        "SELECT script_id,scope,conversation_id,turn_id,ordinal,code,line_count,status,
          console_output,return_preview,error_message,error_line,paused_line,overflow_artifact_id,
          started_ms,ended_ms FROM codemode_runs",
        "SELECT scope,conversation_id,key,value_json,updated_ms FROM codemode_store",
        "SELECT artifact_id,scope,conversation_id,turn_id,script_id,relative_path,total_bytes,
          created_ms FROM codemode_overflow_artifacts",
        "SELECT approval_id,scope,conversation_id,turn_id,script_id,tool_name,title,summary,
          project,command,cwd,path,diff_preview,paused_line,current_mode,can_switch_mode,status,
          decision_note,switched_mode,created_ms,resolved_ms FROM codemode_pending_approvals",
        "SELECT notification_id,project_id,project_name,root_path,branch,commit_oid,summary,
          captain_handoff,changed_files_json,scripts_json,workflow_skills_json,created_ms,
          delivered_ms FROM project_onboarding_notifications",
    ] {
        c.prepare(sql)?;
    }
    let now = activity::now();
    c.execute(
        "UPDATE codemode_runs SET status='interrupted',ended_ms=max(started_ms,?1),paused_line=NULL
         WHERE status='running'",
        [now],
    )?;
    c.execute(
        "UPDATE codemode_pending_approvals SET status='interrupted',resolved_ms=max(created_ms,?1)
         WHERE status='pending'",
        [now],
    )?;
    Ok(())
}

pub(crate) fn installed(c: &Connection) -> Result<bool> {
    c.query_row(
        "SELECT count(*) FROM sqlite_schema WHERE type='table' AND name IN
         ('codemode_runs','codemode_store','codemode_overflow_artifacts',
          'codemode_pending_approvals','project_onboarding_notifications')",
        [],
        |r| match r.get::<_, u32>(0)? {
            0 => Ok(false),
            5 => Ok(true),
            _ => Err(Error::InvalidQuery),
        },
    )
}

pub(crate) struct NewRun<'a> {
    pub(crate) script_id: &'a str,
    pub(crate) scope: Scope,
    pub(crate) conversation_id: &'a str,
    pub(crate) turn_id: &'a str,
    pub(crate) ordinal: u32,
    pub(crate) code: &'a str,
    pub(crate) started_ms: u64,
}

pub(crate) fn insert_run(c: &Connection, run: NewRun<'_>) -> Result<()> {
    c.execute(
        "INSERT INTO codemode_runs(script_id,scope,conversation_id,turn_id,ordinal,code,line_count,
         status,started_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,'running',?8)",
        params![
            run.script_id,
            run.scope.key(),
            run.conversation_id,
            run.turn_id,
            run.ordinal,
            run.code,
            run.code.lines().count(),
            run.started_ms,
        ],
    )?;
    Ok(())
}

pub(crate) fn set_run_paused_line(c: &Connection, id: &str, line: Option<u32>) -> Result<bool> {
    Ok(c.execute(
        "UPDATE codemode_runs SET paused_line=?2 WHERE script_id=?1 AND status='running'",
        params![id, line],
    )? == 1)
}

pub(crate) struct RunOutcome<'a> {
    pub(crate) status: CodemodeScriptStatus,
    pub(crate) console_output: Option<&'a str>,
    pub(crate) return_preview: Option<&'a str>,
    pub(crate) error_message: Option<&'a str>,
    pub(crate) error_line: Option<u32>,
    pub(crate) overflow_artifact_id: Option<&'a str>,
    pub(crate) ended_ms: u64,
}

/// Returns false if already terminal. Commit a success and its store delta in the same transaction.
pub(crate) fn finish_run(c: &Connection, id: &str, out: RunOutcome<'_>) -> Result<bool> {
    if out.status == CodemodeScriptStatus::Running {
        return Err(Error::InvalidQuery);
    }
    Ok(c.execute(
        "UPDATE codemode_runs SET status=?2,console_output=?3,return_preview=?4,error_message=?5,
         error_line=?6,overflow_artifact_id=?7,ended_ms=max(started_ms,?8),paused_line=NULL
         WHERE script_id=?1 AND status='running'",
        params![
            id,
            out.status.as_str(),
            out.console_output,
            out.return_preview,
            out.error_message,
            out.error_line,
            out.overflow_artifact_id,
            out.ended_ms,
        ],
    )? == 1)
}

pub(super) fn turn_window(
    c: &Connection,
    scope: Scope,
    turn_id: &str,
) -> Result<(Option<u64>, Option<u64>)> {
    c.query_row(
        "SELECT min(started_ms),CASE WHEN count(ended_ms)=count(*) THEN max(ended_ms) END
         FROM codemode_runs WHERE scope=?1 AND turn_id=?2",
        params![scope.key(), turn_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
}

pub(crate) fn list_runs_for_turn(
    c: &Connection,
    scope: Scope,
    turn_id: &str,
) -> Result<Vec<CodemodeScriptSummary>> {
    let mut q = c.prepare(
        "SELECT script_id,line_count,status,ended_ms-started_ms,code,console_output,return_preview,
         error_message,error_line,paused_line,overflow_artifact_id FROM codemode_runs
         WHERE scope=?1 AND turn_id=?2 ORDER BY ordinal,script_id",
    )?;
    q.query_map(params![scope.key(), turn_id], |r| {
        Ok(CodemodeScriptSummary {
            script_id: r.get(0)?,
            label: None,
            line_count: r.get(1)?,
            status: CodemodeScriptStatus::parse(&r.get::<_, String>(2)?)
                .ok_or(Error::InvalidQuery)?,
            duration_ms: r.get(3)?,
            code: r.get(4)?,
            console_output: r.get(5)?,
            return_preview: r.get(6)?,
            error_message: r.get(7)?,
            error_line: r.get(8)?,
            paused_line: r.get(9)?,
            overflow_artifact_id: r.get(10)?,
        })
    })?
    .collect()
}

fn json_column<T: serde::de::DeserializeOwned>(r: &Row<'_>, i: usize) -> Result<T> {
    serde_json::from_str(&r.get::<_, String>(i)?)
        .map_err(|err| Error::FromSqlConversionFailure(i, Type::Text, Box::new(err)))
}

pub(crate) fn load_store_snapshot(
    c: &Connection,
    scope: Scope,
    conversation_id: &str,
) -> Result<BTreeMap<String, Value>> {
    let mut q = c.prepare(
        "SELECT key,value_json FROM codemode_store WHERE scope=?1 AND conversation_id=?2",
    )?;
    q.query_map(params![scope.key(), conversation_id], |r| {
        Ok((r.get(0)?, json_column(r, 1)?))
    })?
    .collect()
}

pub(crate) fn commit_store_delta(
    tx: &mut Transaction<'_>,
    scope: Scope,
    conversation_id: &str,
    set: &BTreeMap<String, Value>,
    delete: &[String],
    now_ms: u64,
) -> Result<()> {
    // No partial delta can leak even if the caller handles an error and commits its outer tx.
    let sp = tx.savepoint()?;
    for (key, value) in set {
        sp.execute(
            "INSERT INTO codemode_store(scope,conversation_id,key,value_json,updated_ms)
             VALUES(?1,?2,?3,?4,?5) ON CONFLICT(scope,conversation_id,key) DO UPDATE SET
             value_json=excluded.value_json,updated_ms=excluded.updated_ms",
            params![scope.key(), conversation_id, key, value.to_string(), now_ms],
        )?;
    }
    for key in delete {
        sp.execute(
            "DELETE FROM codemode_store WHERE scope=?1 AND conversation_id=?2 AND key=?3",
            params![scope.key(), conversation_id, key],
        )?;
    }
    sp.commit()
}

pub(crate) fn insert_pending_approval(c: &Connection, card: &PendingApprovalCard) -> Result<()> {
    if card.status != ApprovalStatus::Pending {
        return Err(Error::InvalidQuery);
    }
    c.execute(
        "INSERT INTO codemode_pending_approvals(approval_id,scope,conversation_id,turn_id,script_id,
         tool_name,title,summary,project,command,cwd,path,diff_preview,paused_line,current_mode,
         can_switch_mode,status,created_ms) VALUES
         (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,'pending',?17)",
        params![
            card.approval_id, card.scope.as_str(), card.conversation_id, card.turn_id,
            card.script_id, card.tool_name, card.title, card.summary, card.project, card.command,
            card.cwd, card.path, card.diff_preview, card.paused_line, card.current_mode,
            card.can_switch_mode, card.created_ms,
        ],
    )?;
    Ok(())
}

const APPROVAL: &str =
    "SELECT approval_id,scope,conversation_id,turn_id,script_id,tool_name,title,summary,
     project,command,cwd,path,diff_preview,paused_line,current_mode,can_switch_mode,status,created_ms
     FROM codemode_pending_approvals";

fn approval(r: &Row<'_>) -> Result<PendingApprovalCard> {
    Ok(PendingApprovalCard {
        approval_id: r.get(0)?,
        scope: ConversationScope::parse(&r.get::<_, String>(1)?).ok_or(Error::InvalidQuery)?,
        conversation_id: r.get(2)?,
        turn_id: r.get(3)?,
        script_id: r.get(4)?,
        tool_name: r.get(5)?,
        title: r.get(6)?,
        summary: r.get(7)?,
        project: r.get(8)?,
        command: r.get(9)?,
        cwd: r.get(10)?,
        path: r.get(11)?,
        diff_preview: r.get(12)?,
        paused_line: r.get(13)?,
        current_mode: r.get(14)?,
        can_switch_mode: r.get(15)?,
        can_approve_for_session: false,
        status: ApprovalStatus::parse(&r.get::<_, String>(16)?).ok_or(Error::InvalidQuery)?,
        created_ms: r.get(17)?,
    })
}

pub(crate) fn get_approval(c: &Connection, id: &str) -> Result<Option<PendingApprovalCard>> {
    c.query_row(&format!("{APPROVAL} WHERE approval_id=?1"), [id], approval)
        .optional()
}

pub(crate) fn active_pending_approval_for_turn(
    c: &Connection,
    scope: Scope,
    turn_id: &str,
) -> Result<Option<PendingApprovalCard>> {
    c.query_row(
        &format!(
            "{APPROVAL} WHERE scope=?1 AND turn_id=?2 AND status='pending'
                  ORDER BY created_ms,approval_id LIMIT 1"
        ),
        params![scope.key(), turn_id],
        approval,
    )
    .optional()
}

/// Atomic compare-and-set. A stale/duplicate decision cannot resume a second call.
pub(crate) fn resolve_approval(
    c: &Connection,
    id: &str,
    request: &ApprovalDecisionRequest,
    now_ms: u64,
) -> Result<Option<ApprovalStatus>> {
    let status = match (request.decision, request.mode.as_deref()) {
        (ApprovalDecision::ApproveOnce | ApprovalDecision::ApproveForSession, None) => {
            ApprovalStatus::Approved
        }
        (ApprovalDecision::Deny, None) => ApprovalStatus::Denied,
        (
            ApprovalDecision::SwitchMode,
            Some("ask_for_approval" | "accept_edits" | "full_access"),
        ) => ApprovalStatus::ModeSwitched,
        _ => return Err(Error::InvalidQuery),
    };
    let changed = c.execute(
        "UPDATE codemode_pending_approvals SET status=?2,decision_note=?3,switched_mode=?4,
         resolved_ms=max(created_ms,?5) WHERE approval_id=?1 AND status='pending'
         AND (?2!='mode_switched' OR can_switch_mode=1)",
        params![id, status.as_str(), request.note, request.mode, now_ms],
    )?;
    Ok((changed == 1).then_some(status))
}

pub(crate) fn interrupt_pending_approvals_for_conversation(
    c: &Connection,
    scope: Scope,
    conversation_id: &str,
    now_ms: u64,
) -> Result<usize> {
    c.execute(
        "UPDATE codemode_pending_approvals SET status='interrupted',resolved_ms=max(created_ms,?3)
         WHERE scope=?1 AND conversation_id=?2 AND status='pending'",
        params![scope.key(), conversation_id, now_ms],
    )
}

pub(crate) struct OnboardingNotification {
    pub(crate) notification_id: String,
    pub(crate) project_id: String,
    pub(crate) project_name: String,
    pub(crate) root_path: String,
    pub(crate) branch: String,
    pub(crate) commit_oid: String,
    pub(crate) summary: String,
    pub(crate) captain_handoff: String,
    pub(crate) changed_files: Vec<Value>,
    pub(crate) scripts: Vec<Value>,
    pub(crate) workflow_skills: Vec<Value>,
    pub(crate) created_ms: u64,
}

pub(crate) fn insert_onboarding_notification(
    c: &Connection,
    n: &OnboardingNotification,
) -> Result<()> {
    let json = |v: &[Value]| {
        serde_json::to_string(v).map_err(|e| Error::ToSqlConversionFailure(Box::new(e)))
    };
    c.execute(
        "INSERT INTO project_onboarding_notifications(notification_id,project_id,project_name,root_path,
         branch,commit_oid,summary,captain_handoff,changed_files_json,scripts_json,workflow_skills_json,
         created_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
        params![
            n.notification_id, n.project_id, n.project_name, n.root_path, n.branch, n.commit_oid,
            n.summary, n.captain_handoff, json(&n.changed_files)?, json(&n.scripts)?,
            json(&n.workflow_skills)?, n.created_ms,
        ],
    )?;
    Ok(())
}

pub(crate) fn list_undelivered_onboarding_notifications(
    c: &Connection,
) -> Result<Vec<OnboardingNotification>> {
    let mut q = c.prepare(
        "SELECT notification_id,project_id,project_name,root_path,branch,commit_oid,summary,
         captain_handoff,changed_files_json,scripts_json,workflow_skills_json,created_ms
         FROM project_onboarding_notifications WHERE delivered_ms IS NULL ORDER BY created_ms,notification_id",
    )?;
    q.query_map([], |r| {
        Ok(OnboardingNotification {
            notification_id: r.get(0)?,
            project_id: r.get(1)?,
            project_name: r.get(2)?,
            root_path: r.get(3)?,
            branch: r.get(4)?,
            commit_oid: r.get(5)?,
            summary: r.get(6)?,
            captain_handoff: r.get(7)?,
            changed_files: json_column(r, 8)?,
            scripts: json_column(r, 9)?,
            workflow_skills: json_column(r, 10)?,
            created_ms: r.get(11)?,
        })
    })?
    .collect()
}

/// Mark only the items actually injected, in the caller's acceptance transaction.
pub(crate) fn mark_onboarding_notifications_delivered(
    tx: &Transaction<'_>,
    ids: &[String],
    now_ms: u64,
) -> Result<()> {
    for id in ids {
        tx.execute(
            "UPDATE project_onboarding_notifications SET delivered_ms=max(created_ms,?2)
             WHERE notification_id=?1 AND delivered_ms IS NULL",
            params![id, now_ms],
        )?;
    }
    Ok(())
}

// Artifact names in SQLite are relative to one private Host directory, never a caller path.
const MAX_SLICE_BYTES: u64 = 40 * 1024;

fn artifact_name(id: &str) -> std::result::Result<String, String> {
    if !(1..=128).contains(&id.len())
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err("invalid artifact ID".into());
    }
    Ok(format!("{id}.txt"))
}

#[cfg(target_os = "linux")]
fn artifact_dir(root: &Path, create: bool) -> std::io::Result<(std::fs::File, std::path::PathBuf)> {
    use std::fs::{DirBuilder, OpenOptions};
    use std::io::ErrorKind;
    use std::os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    };

    // Pin both directories. NOFOLLOW on a leaf alone does not stop replacement of its parent.
    let open_dir = |path: &Path| {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)
    };
    let root = open_dir(root)?;
    let dir = Path::new("/proc/self/fd")
        .join(root.as_raw_fd().to_string())
        .join("codemode-artifacts");
    if create
        && let Err(e) = DirBuilder::new().mode(0o700).create(&dir)
        && e.kind() != ErrorKind::AlreadyExists
    {
        return Err(e);
    }
    let handle = open_dir(&dir)?;
    let metadata = handle.metadata()?;
    if metadata.mode() & 0o077 != 0 || metadata.uid() != root.metadata()?.uid() {
        return Err(std::io::Error::new(
            ErrorKind::PermissionDenied,
            "not a private Host artifact directory",
        ));
    }
    let anchored = Path::new("/proc/self/fd").join(handle.as_raw_fd().to_string());
    Ok((handle, anchored))
}

#[cfg(not(target_os = "linux"))]
fn artifact_dir(_: &Path, _: bool) -> std::io::Result<(std::fs::File, std::path::PathBuf)> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "anchored Code Mode artifact I/O requires Linux",
    ))
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[allow(
    clippy::too_many_arguments,
    reason = "Wave 1 artifact storage contract"
)]
pub(crate) fn save_overflow_artifact(
    c: &Connection,
    data_root: &Path,
    artifact_id: &str,
    scope: Scope,
    conversation_id: &str,
    turn_id: &str,
    script_id: Option<&str>,
    content: &[u8],
    now_ms: u64,
) -> std::result::Result<String, String> {
    use std::io::Write;
    let name = artifact_name(artifact_id)?;
    std::str::from_utf8(content).map_err(err)?;
    // A missing file does not free a previously receipted ID for reuse.
    let reserved: bool = c
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM codemode_overflow_artifacts WHERE artifact_id=?1)",
            [artifact_id],
            |r| r.get(0),
        )
        .map_err(err)?;
    if reserved {
        return Err("artifact ID already recorded".into());
    }
    let (directory, anchored) = artifact_dir(data_root, true).map_err(err)?;
    let dest = anchored.join(&name);
    let mut temp = tempfile::NamedTempFile::new_in(anchored).map_err(err)?;
    temp.write_all(content).map_err(err)?;
    temp.as_file().sync_all().map_err(err)?;
    // persist_noclobber atomically publishes only if the destination did not already exist.
    temp.persist_noclobber(&dest).map_err(err)?;
    let publish = || -> std::result::Result<String, String> {
        directory.sync_all().map_err(err)?;
        c.execute(
            "INSERT INTO codemode_overflow_artifacts(artifact_id,scope,conversation_id,turn_id,
             script_id,relative_path,total_bytes,created_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                artifact_id,
                scope.key(),
                conversation_id,
                turn_id,
                script_id,
                name,
                content.len(),
                now_ms,
            ],
        )
        .map_err(err)?;
        Ok(artifact_id.to_owned())
    };
    let result = publish();
    if result.is_err() {
        // Our no-replace publish succeeded, but this new file has no committed receipt.
        let _ = std::fs::remove_file(dest);
    }
    result
}

pub(crate) fn read_overflow_slice(
    c: &Connection,
    data_root: &Path,
    artifact_id: &str,
    offset_bytes: u64,
    limit_bytes: u64,
) -> std::result::Result<Option<CodemodeOverflowSlice>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let expected = artifact_name(artifact_id)?;
    let row = c.query_row(
        "SELECT relative_path,total_bytes FROM codemode_overflow_artifacts WHERE artifact_id=?1",
        [artifact_id],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, u64>(1)?)),
    ).optional().map_err(err)?;
    let Some((name, total)) = row else {
        return Ok(None);
    };
    if name != expected {
        return Err("invalid stored artifact path".into());
    }
    let (_directory, anchored) = artifact_dir(data_root, false).map_err(err)?;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut file = options.open(anchored.join(name)).map_err(err)?;
    let metadata = file.metadata().map_err(err)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.nlink() != 1 {
            return Err("unexpected hard-linked artifact".into());
        }
    }
    if !metadata.is_file() || metadata.len() != total {
        return Err("artifact differs from its receipt".into());
    }
    let start = offset_bytes.min(total);
    let limit = limit_bytes.min(MAX_SLICE_BYTES);
    // At most three continuation bytes are skipped at the left edge. Never allocate by file size.
    let mut bytes = vec![0; (total - start).min(limit + 3) as usize];
    file.seek(SeekFrom::Start(start)).map_err(err)?;
    file.read_exact(&mut bytes).map_err(err)?;
    let skip = bytes.iter().take_while(|b| **b & 0xc0 == 0x80).count();
    if skip > 3 || (start == 0 && skip != 0) {
        return Err("invalid UTF-8 in artifact".into());
    }
    let piece = &bytes[skip..bytes.len().min(skip + limit as usize)];
    let content = match std::str::from_utf8(piece) {
        Ok(s) => s,
        Err(e) if e.error_len().is_none() && start + ((skip + piece.len()) as u64) < total => {
            std::str::from_utf8(&piece[..e.valid_up_to()]).map_err(err)?
        }
        Err(e) => return Err(err(e)),
    };
    let offset = start + skip as u64;
    let returned = content.len() as u64;
    Ok(Some(CodemodeOverflowSlice {
        artifact_id: artifact_id.to_owned(),
        content: content.to_owned(),
        offset_bytes: offset,
        returned_bytes: returned,
        total_bytes: total,
        truncated: offset + returned < total,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sakti_protocol::{ToolKind, ToolStatus};
    use serde_json::json;

    fn db() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        install(&db).unwrap();
        db
    }

    fn run(id: &str) -> NewRun<'_> {
        NewRun {
            script_id: id,
            scope: Scope::Worker,
            conversation_id: "conversation",
            turn_id: "turn",
            ordinal: 1,
            code: "console.log(1);\nreturn 2;",
            started_ms: 7,
        }
    }

    fn card(id: &str) -> PendingApprovalCard {
        PendingApprovalCard {
            approval_id: id.into(),
            scope: ConversationScope::Worker,
            conversation_id: "conversation".into(),
            turn_id: "turn".into(),
            script_id: "s".into(),
            tool_name: "edit".into(),
            title: "Allow edit?".into(),
            summary: "Edit test file".into(),
            project: Some("p".into()),
            command: None,
            cwd: None,
            path: Some("src/x.rs".into()),
            diff_preview: Some("+new".into()),
            paused_line: Some(2),
            current_mode: Some("ask_for_approval".into()),
            can_switch_mode: true,
            can_approve_for_session: false,
            status: ApprovalStatus::Pending,
            created_ms: 10,
        }
    }

    #[test]
    fn legacy_v15_activity_upgrade_is_lossless_and_repeatable() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "PRAGMA user_version=15;
             CREATE TABLE conversation_tool_calls(
               scope TEXT NOT NULL CHECK(scope IN ('plan','specify')),turn_id TEXT NOT NULL,
               ordinal INTEGER NOT NULL CHECK(ordinal BETWEEN 1 AND 65),
               name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 64),
               started_ms INTEGER NOT NULL CHECK(started_ms >= 0),
               ended_ms INTEGER CHECK(ended_ms >= started_ms),failed INTEGER CHECK(failed IN (0,1)),
               PRIMARY KEY(scope,turn_id,ordinal)) STRICT;
             INSERT INTO conversation_tool_calls VALUES('plan','prior',1,'read',3,5,1),
               ('specify','prior',1,'write',8,NULL,NULL);",
        )
        .unwrap();
        activity::install(&db).unwrap();
        assert!(!installed(&db).unwrap()); // Standalone service fixture: only activity installed.
        for key in [
            "plan",
            "onboarding",
            "specify",
            "worker",
            "verify",
            "subagent",
        ] {
            let scope = Scope::from_protocol(ConversationScope::parse(key).unwrap());
            assert_eq!(scope.key(), key);
            assert_eq!(activity::start(&db, scope, "now", "x", 8).unwrap(), Some(1));
        }
        activity::install(&db).unwrap();
        let old = activity::read(&db, Scope::Plan, "prior", false)
            .unwrap()
            .unwrap();
        assert_eq!((old.started_ms, old.ended_ms), (3, Some(5)));
        assert_eq!(old.calls[0].name.as_deref(), Some("read"));
        assert_eq!(old.calls[0].ordinal, 1);
        assert_eq!(old.calls[0].status, ToolStatus::Failed);
        assert_eq!(old.calls[0].kind, ToolKind::Other);
        assert!(old.scripts.is_empty());
        let open = activity::read(&db, Scope::Specify, "prior", true)
            .unwrap()
            .unwrap();
        assert_eq!(open.ended_ms, None);
        assert_eq!(open.calls[0].status, ToolStatus::Running);
        assert_eq!(
            db.query_row("SELECT count(*) FROM conversation_tool_calls", [], |r| r
                .get::<_, u32>(0))
                .unwrap(),
            8
        );
        assert_eq!(
            db.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
                .unwrap(),
            15
        );
    }

    #[test]
    fn recovery_parks_only_live_receipts_and_never_replays() {
        let db = db();
        insert_run(&db, run("s")).unwrap();
        assert!(set_run_paused_line(&db, "s", Some(2)).unwrap());
        insert_pending_approval(&db, &card("wait")).unwrap();
        let finish = || RunOutcome {
            status: CodemodeScriptStatus::Completed,
            console_output: Some("1"),
            return_preview: Some("2"),
            error_message: None,
            error_line: None,
            overflow_artifact_id: None,
            ended_ms: 11,
        };
        insert_run(
            &db,
            NewRun {
                ordinal: 2,
                ..run("done")
            },
        )
        .unwrap();
        assert!(finish_run(&db, "done", finish()).unwrap());
        assert!(!finish_run(&db, "done", finish()).unwrap());
        install(&db).unwrap();
        let runs = list_runs_for_turn(&db, Scope::Worker, "turn").unwrap();
        assert_eq!(runs[0].status, CodemodeScriptStatus::Interrupted);
        assert!(runs[0].duration_ms.is_some());
        assert_eq!(runs[0].paused_line, None);
        assert_eq!(runs[1].status, CodemodeScriptStatus::Completed);
        assert_eq!(runs[1].duration_ms, Some(4));
        assert_eq!(runs[1].console_output.as_deref(), Some("1"));
        assert_eq!(
            get_approval(&db, "wait").unwrap().unwrap().status,
            ApprovalStatus::Interrupted
        );
        assert!(
            active_pending_approval_for_turn(&db, Scope::Worker, "turn")
                .unwrap()
                .is_none()
        );
        install(&db).unwrap();
        assert_eq!(
            list_runs_for_turn(&db, Scope::Worker, "turn").unwrap(),
            runs
        );
    }

    #[test]
    fn approval_transitions_are_scoped_one_shot_decisions() {
        let db = db();
        for (id, decision, mode, expected) in [
            (
                "allow",
                ApprovalDecision::ApproveOnce,
                None,
                ApprovalStatus::Approved,
            ),
            ("deny", ApprovalDecision::Deny, None, ApprovalStatus::Denied),
            (
                "switch",
                ApprovalDecision::SwitchMode,
                Some("accept_edits".into()),
                ApprovalStatus::ModeSwitched,
            ),
        ] {
            insert_pending_approval(&db, &card(id)).unwrap();
            let request = ApprovalDecisionRequest {
                decision,
                mode,
                note: Some("human".into()),
            };
            assert_eq!(
                resolve_approval(&db, id, &request, 9).unwrap(),
                Some(expected)
            );
            assert_eq!(resolve_approval(&db, id, &request, 12).unwrap(), None);
            assert_eq!(get_approval(&db, id).unwrap().unwrap().status, expected);
        }
        let mut locked = card("locked");
        locked.can_switch_mode = false;
        insert_pending_approval(&db, &locked).unwrap();
        let req = ApprovalDecisionRequest {
            decision: ApprovalDecision::SwitchMode,
            note: None,
            mode: Some("full_access".into()),
        };
        assert_eq!(resolve_approval(&db, "locked", &req, 9).unwrap(), None);
        assert_eq!(
            interrupt_pending_approvals_for_conversation(&db, Scope::Plan, "conversation", 5)
                .unwrap(),
            0
        );
        assert_eq!(
            interrupt_pending_approvals_for_conversation(&db, Scope::Worker, "conversation", 5)
                .unwrap(),
            1
        );
        assert_eq!(
            get_approval(&db, "locked").unwrap().unwrap().status,
            ApprovalStatus::Interrupted
        );
    }

    #[test]
    fn store_applies_a_delta_atomically_and_survives_reopen() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("host.sqlite3");
        let mut db = Connection::open(&path).unwrap();
        install(&db).unwrap();
        let mut tx = db.transaction().unwrap();
        let initial = BTreeMap::from([("a".into(), json!(1)), ("b".into(), json!(2))]);
        commit_store_delta(&mut tx, Scope::Plan, "c", &initial, &[], 1).unwrap();
        commit_store_delta(&mut tx, Scope::Worker, "c", &initial, &[], 1).unwrap();
        tx.commit().unwrap();

        let mut tx = db.transaction().unwrap();
        let modified = BTreeMap::from([("a".into(), json!({"nested":[1,null]}))]);
        commit_store_delta(&mut tx, Scope::Plan, "c", &modified, &["b".into()], 2).unwrap();
        tx.execute_batch(
            "CREATE TEMP TRIGGER fail_second BEFORE INSERT ON codemode_store WHEN NEW.key='y'
             BEGIN SELECT RAISE(ABORT,'fault'); END;",
        )
        .unwrap();
        let invalid = BTreeMap::from([("x".into(), json!(1)), ("y".into(), json!(1))]);
        assert!(commit_store_delta(&mut tx, Scope::Plan, "c", &invalid, &[], 3).is_err());
        tx.commit().unwrap(); // Even committing the outer tx must not publish the first set.
        drop(db);

        let db = Connection::open(&path).unwrap();
        assert_eq!(
            load_store_snapshot(&db, Scope::Plan, "c").unwrap(),
            modified
        );
        assert_eq!(
            load_store_snapshot(&db, Scope::Worker, "c").unwrap(),
            initial
        );
        assert!(
            load_store_snapshot(&db, Scope::Plan, "other")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn turn_projection_includes_scripts_approvals_and_child_receipts() {
        let db = db();
        activity::install(&db).unwrap();
        insert_run(&db, run("s")).unwrap();
        // Scripts with no inner tools must remain visible, not disappear with an empty calls list.
        let empty = activity::read(&db, Scope::Worker, "turn", true)
            .unwrap()
            .unwrap();
        assert_eq!(empty.started_ms, 7);
        assert!(empty.calls.is_empty());
        assert_eq!(empty.scripts[0].line_count, 2);

        let ordinal = activity::start_child(
            &db,
            Scope::Worker,
            "turn",
            "subagent",
            10,
            activity::ChildCallMeta {
                kind: ToolKind::Read,
                path: Some("x"),
                parent_script_id: Some("s"),
                project: Some("p"),
                target_summary: Some("file"),
                detail_preview: Some("opening"),
                parallel_group: Some("g"),
            },
        )
        .unwrap()
        .unwrap();
        db.execute(
            "INSERT INTO subagent_runs(id,parent_scope,parent_id,parent_ordinal,preset,arguments,title,
             task,status,started_ms) VALUES('sub','worker','turn',?1,'explore','{}','look','read','running',10)",
            [ordinal],
        ).unwrap();
        let pending = card("wait");
        insert_pending_approval(&db, &pending).unwrap();
        activity::set_pending_approval(&db, Scope::Worker, "turn", ordinal, true).unwrap();
        let snapshot = activity::read(&db, Scope::Worker, "turn", true)
            .unwrap()
            .unwrap();
        assert_eq!(snapshot.pending_approval, Some(pending));
        assert_eq!(snapshot.scripts[0].script_id, "s");
        let child = &snapshot.calls[0];
        assert_eq!(child.kind, ToolKind::Read);
        assert_eq!(child.status, ToolStatus::PendingApproval);
        assert_eq!(child.path.as_deref(), Some("x"));
        assert_eq!(child.project.as_deref(), Some("p"));
        assert_eq!(child.target_summary.as_deref(), Some("file"));
        assert_eq!(child.detail_preview.as_deref(), Some("opening"));
        assert_eq!(child.parallel_group.as_deref(), Some("g"));
        assert_eq!(child.parent_script_id.as_deref(), Some("s"));
        assert_eq!(child.explore_run.as_ref().unwrap().id, "sub");
        let idle = activity::read(&db, Scope::Worker, "turn", false)
            .unwrap()
            .unwrap();
        assert_eq!(idle.calls[0].status, ToolStatus::Interrupted);
        activity::settle_child(
            &db,
            Scope::Worker,
            "turn",
            ordinal,
            false,
            Some(20),
            Some("ok"),
        )
        .unwrap();
        let done = activity::read(&db, Scope::Worker, "turn", true)
            .unwrap()
            .unwrap();
        assert_eq!(done.calls[0].status, ToolStatus::Completed);
        assert_eq!(done.calls[0].duration_ms, Some(20));
        assert_eq!(done.calls[0].detail_preview.as_deref(), Some("ok"));
        assert!(
            activity::read(&db, Scope::Verify, "turn", true)
                .unwrap()
                .is_none()
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn overflow_slices_respect_utf8_and_never_follow_or_overwrite_paths() {
        use std::os::unix::fs::symlink;
        let db = db();
        let root = tempfile::tempdir().unwrap();
        let save = |id, content: &[u8]| {
            save_overflow_artifact(
                &db,
                root.path(),
                id,
                Scope::Worker,
                "c",
                "t",
                None,
                content,
                3,
            )
        };
        let read = |id, off, n| read_overflow_slice(&db, root.path(), id, off, n);
        assert!(read("missing", 0, 1).unwrap().is_none());
        assert!(save("../escape", b"x").is_err());
        assert!(read("../escape", 0, 1).is_err());

        let outside = tempfile::tempdir().unwrap();
        let dir = root.path().join("codemode-artifacts");
        symlink(outside.path(), &dir).unwrap();
        assert!(save("bad", b"x").is_err());
        assert!(!outside.path().join("bad.txt").exists());
        std::fs::remove_file(&dir).unwrap();

        let content = "a€水😀xyz";
        assert_eq!(save("one", content.as_bytes()).unwrap(), "one");
        assert!(save("one", b"overwrite").is_err());
        let slice = read("one", 2, 5).unwrap().unwrap(); // inside €; do not split 😀 at right
        assert_eq!(
            (slice.offset_bytes, slice.returned_bytes, slice.total_bytes),
            (4, 3, 14)
        );
        assert_eq!(slice.content, "水");
        assert!(slice.truncated);
        let tail = read("one", 7, u64::MAX).unwrap().unwrap();
        assert_eq!(tail.content, "😀xyz");
        assert!(!tail.truncated);
        let eof = read("one", u64::MAX, u64::MAX).unwrap().unwrap();
        assert_eq!(
            (eof.offset_bytes, eof.returned_bytes, eof.truncated),
            (14, 0, false)
        );
        save("large", &vec![b'x'; 100_000]).unwrap();
        assert_eq!(
            read("large", 0, u64::MAX).unwrap().unwrap().returned_bytes,
            MAX_SLICE_BYTES
        );

        let file = dir.join("one.txt");
        let target = outside.path().join("secret");
        std::fs::write(&target, content).unwrap();
        std::fs::remove_file(&file).unwrap();
        assert!(save("one", b"replace missing file under prior receipt").is_err());
        assert!(!file.exists());
        std::fs::hard_link(&target, &file).unwrap();
        assert!(read("one", 0, 20).is_err());
        std::fs::remove_file(&file).unwrap();
        symlink(&target, &file).unwrap();
        assert!(read("one", 0, 20).is_err());
        assert!(save("one", b"overwrite").is_err());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), content);
        db.execute(
            "UPDATE codemode_overflow_artifacts SET relative_path='../secret'",
            [],
        )
        .unwrap();
        assert!(read("one", 0, 1).is_err());
    }

    #[test]
    fn onboarding_handoff_is_bounded_and_delivered_only_once() {
        let mut db = db();
        let mut n = OnboardingNotification {
            notification_id: "n".into(),
            project_id: "p".into(),
            project_name: "Project".into(),
            root_path: "/repo".into(),
            branch: "main".into(),
            commit_oid: "a".repeat(40),
            summary: "ready".into(),
            captain_handoff: "é".repeat(8192),
            changed_files: vec![json!("README")],
            scripts: vec![json!({"name":"test"})],
            workflow_skills: vec![json!("review")],
            created_ms: 5,
        };
        insert_onboarding_notification(&db, &n).unwrap();
        n.notification_id = "oversize".into();
        n.captain_handoff.push('x');
        assert!(insert_onboarding_notification(&db, &n).is_err());
        let seen = list_undelivered_onboarding_notifications(&db).unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].captain_handoff.len(), 16_384);
        assert_eq!(seen[0].changed_files, n.changed_files);
        assert_eq!(seen[0].scripts, n.scripts);
        assert_eq!(seen[0].workflow_skills, n.workflow_skills);
        let tx = db.transaction().unwrap();
        mark_onboarding_notifications_delivered(&tx, &["n".into()], 3).unwrap();
        tx.commit().unwrap();
        assert!(
            list_undelivered_onboarding_notifications(&db)
                .unwrap()
                .is_empty()
        );
    }
}
