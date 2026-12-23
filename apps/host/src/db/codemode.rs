//! Code Mode's durable receipts and conversation-local scratch state.
#[cfg(test)]
use super::activity;
use super::activity::Scope;
use reylo::sqlx::{self, Connection as _, SqliteConnection};
use sakti_protocol::{
    ApprovalDecision, ApprovalDecisionRequest, ApprovalStatus, CodemodeOverflowSlice,
    CodemodeScriptStatus, CodemodeScriptSummary, ConversationScope, PendingApprovalCard,
};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

#[path = "codemode/approvals.rs"]
pub(crate) mod approvals;

#[path = "codemode/bash_output.rs"]
pub(crate) mod bash_output;

#[rustfmt::skip]
#[allow(dead_code, reason = "Reylo generates additional query methods")]
#[allow(clippy::clone_on_copy, reason = "Reylo 0.13 clones borrowed query parameters")]
#[path = "codemode_queries.rs"]
mod queries;

#[cfg(test)]
const SCHEMA: &str = include_str!("../../tests/fixtures/schema/codemode.sql");

#[cfg(test)]
pub(crate) async fn install_sqlx(db: &mut SqliteConnection) -> sqlx::Result<()> {
    sqlx::raw_sql(SCHEMA).execute(&mut *db).await?;
    bash_output::install_sqlx(&mut *db).await?;
    for probe in [
        "SELECT script_id,scope,conversation_id,turn_id,ordinal,code,line_count,status,
          console_output,return_preview,error_message,error_line,paused_line,overflow_artifact_id,
          started_ms,ended_ms FROM codemode_runs LIMIT 0",
        "SELECT scope,conversation_id,key,value_json,updated_ms FROM codemode_store LIMIT 0",
        "SELECT artifact_id,scope,conversation_id,turn_id,script_id,relative_path,total_bytes,
          created_ms FROM codemode_overflow_artifacts LIMIT 0",
        "SELECT approval_id,scope,conversation_id,turn_id,script_id,tool_name,title,summary,
          project,command,cwd,path,diff_preview,paused_line,current_mode,can_switch_mode,status,
          decision_note,switched_mode,created_ms,resolved_ms FROM codemode_pending_approvals LIMIT 0",
        "SELECT notification_id,project_id,project_name,root_path,branch,commit_oid,summary,
          captain_handoff,changed_files_json,scripts_json,workflow_skills_json,created_ms,
          delivered_ms FROM project_onboarding_notifications LIMIT 0",
    ] {
        sqlx::query(probe).fetch_optional(&mut *db).await?;
    }
    let ended_ms = integer(activity::now())?;
    sqlx::query(
        "UPDATE codemode_runs
         SET status = 'interrupted', ended_ms = MAX(started_ms, ?1), paused_line = NULL
         WHERE status = 'running'",
    )
    .bind(ended_ms)
    .execute(&mut *db)
    .await?;
    sqlx::query(
        "UPDATE codemode_pending_approvals
         SET status = 'interrupted', resolved_ms = MAX(created_ms, ?1)
         WHERE status = 'pending'",
    )
    .bind(ended_ms)
    .execute(&mut *db)
    .await?;
    Ok(())
}

const INSTALLED_TABLE_COUNT: &str =
    "SELECT count(*) FROM sqlite_schema WHERE type='table' AND name IN
         ('codemode_runs','codemode_store','codemode_overflow_artifacts',
          'codemode_pending_approvals','project_onboarding_notifications')";

#[cfg(test)]
pub(crate) async fn installed_sqlx(db: &mut SqliteConnection) -> sqlx::Result<bool> {
    match sqlx::query_scalar::<_, u32>(INSTALLED_TABLE_COUNT)
        .fetch_one(db)
        .await?
    {
        0 => Ok(false),
        5 => Ok(true),
        _ => Err(sqlx::Error::Protocol("Incomplete Code Mode schema".into())),
    }
}

pub(crate) struct NewRun<'a> {
    pub(crate) script_id: &'a str,
    pub(crate) scope: Scope,
    pub(crate) conversation_id: &'a str,
    pub(crate) turn_id: &'a str,
    pub(crate) code: &'a str,
    pub(crate) started_ms: u64,
}

pub(crate) async fn admit_run(db: &mut SqliteConnection, run: NewRun<'_>) -> sqlx::Result<()> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let scope = run.scope.key();
    let next = queries::next_run_ordinal::Query {
        scope,
        turn_id: run.turn_id,
    }
    .run(&mut *tx)
    .await?;
    queries::insert_run::Query {
        script_id: run.script_id,
        scope,
        conversation_id: run.conversation_id,
        turn_id: run.turn_id,
        ordinal: next.ordinal,
        code: run.code,
        line_count: integer(run.code.lines().count())?,
        started_ms: integer(run.started_ms)?,
    }
    .run(&mut *tx)
    .await?;
    tx.commit().await
}

fn integer(value: impl TryInto<i64, Error = std::num::TryFromIntError>) -> sqlx::Result<i64> {
    value
        .try_into()
        .map_err(|error| sqlx::Error::Encode(Box::new(error)))
}

pub(crate) async fn run_summary(
    db: &mut SqliteConnection,
    script_id: &str,
) -> sqlx::Result<CodemodeScriptSummary> {
    fn decode<T: TryFrom<i64, Error = std::num::TryFromIntError>>(value: i64) -> sqlx::Result<T> {
        value
            .try_into()
            .map_err(|error| sqlx::Error::Decode(Box::new(error)))
    }
    let row = queries::get_run_summary::Query { script_id }
        .run(db)
        .await?
        .ok_or(sqlx::Error::RowNotFound)?;
    Ok(CodemodeScriptSummary {
        script_id: row.script_id,
        label: None,
        line_count: decode(row.line_count)?,
        status: CodemodeScriptStatus::parse(&row.status)
            .ok_or_else(|| sqlx::Error::Protocol("Invalid script status".into()))?,
        duration_ms: row.duration_ms.map(decode).transpose()?,
        code: row.code,
        console_output: row.console_output,
        return_preview: row.return_preview,
        error_message: row.error_message,
        error_line: row.error_line.map(decode).transpose()?,
        paused_line: row.paused_line.map(decode).transpose()?,
        overflow_artifact_id: row.overflow_artifact_id,
    })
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
pub(crate) async fn settle_run(
    db: &mut SqliteConnection,
    id: &str,
    out: RunOutcome<'_>,
) -> sqlx::Result<bool> {
    if out.status == CodemodeScriptStatus::Running {
        return Err(sqlx::Error::Protocol(
            "Cannot settle a running script".into(),
        ));
    }
    Ok(queries::finish_run::Query {
        script_id: id,
        status: out.status.as_str(),
        console_output: out.console_output,
        return_preview: out.return_preview,
        error_message: out.error_message,
        error_line: out.error_line.map(i64::from),
        overflow_artifact_id: out.overflow_artifact_id,
        ended_ms: integer(out.ended_ms)?,
    }
    .run(db)
    .await?
        == 1)
}

pub(crate) async fn load_store(
    db: &mut SqliteConnection,
    scope: Scope,
    conversation_id: &str,
) -> sqlx::Result<BTreeMap<String, Value>> {
    queries::load_store_snapshot::Query {
        scope: scope.key(),
        conversation_id,
    }
    .run(db)
    .await?
    .into_iter()
    .map(|row| {
        let value = serde_json::from_str(&row.value_json)
            .map_err(|error| sqlx::Error::Decode(Box::new(error)))?;
        Ok((row.key, value))
    })
    .collect()
}

pub(crate) async fn apply_store_delta(
    db: &mut SqliteConnection,
    scope: Scope,
    conversation_id: &str,
    set: &BTreeMap<String, Value>,
    delete: &[String],
    now_ms: u64,
) -> sqlx::Result<i64> {
    let scope = scope.key();
    let updated_ms = integer(now_ms)?;
    let mut savepoint = db.begin().await?;
    for (key, value) in set {
        queries::write_store_value::Query {
            scope,
            conversation_id,
            key,
            value_json: &value.to_string(),
            updated_ms,
        }
        .run(&mut *savepoint)
        .await?;
    }
    for key in delete {
        queries::delete_store_value::Query {
            scope,
            conversation_id,
            key,
        }
        .run(&mut *savepoint)
        .await?;
    }
    let row = queries::count_store_bytes::Query {
        scope,
        conversation_id,
    }
    .run(&mut *savepoint)
    .await?;
    savepoint.commit().await?;
    Ok(row.bytes)
}

pub(crate) async fn active_pending_approval_for_turn_sqlx(
    db: &mut SqliteConnection,
    scope: Scope,
    turn_id: &str,
) -> sqlx::Result<Option<PendingApprovalCard>> {
    let row = super::activity::queries::get_turn_approval::Query {
        scope: scope.key(),
        turn_id,
    }
    .run(db)
    .await?;
    row.map(|row| {
        Ok(PendingApprovalCard {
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
            paused_line: row
                .paused_line
                .map(u32::try_from)
                .transpose()
                .map_err(|error| sqlx::Error::Decode(Box::new(error)))?,
            current_mode: row.current_mode,
            can_switch_mode: row.can_switch_mode != 0,
            can_approve_for_session: false,
            status: ApprovalStatus::Pending,
            created_ms: u64::try_from(row.created_ms)
                .map_err(|error| sqlx::Error::Decode(Box::new(error)))?,
        })
    })
    .transpose()
}

fn approval_status(request: &ApprovalDecisionRequest) -> Option<ApprovalStatus> {
    match (request.decision, request.mode.as_deref()) {
        (ApprovalDecision::ApproveOnce | ApprovalDecision::ApproveForSession, None) => {
            Some(ApprovalStatus::Approved)
        }
        (ApprovalDecision::Deny, None) => Some(ApprovalStatus::Denied),
        (
            ApprovalDecision::SwitchMode,
            Some("ask_for_approval" | "accept_edits" | "full_access"),
        ) => Some(ApprovalStatus::ModeSwitched),
        _ => None,
    }
}

const RESOLVE_APPROVAL: &str =
    "UPDATE codemode_pending_approvals SET status=?2,decision_note=?3,switched_mode=?4,
     resolved_ms=max(created_ms,?5) WHERE approval_id=?1 AND status='pending'
     AND (?2!='mode_switched' OR can_switch_mode=1)";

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

pub(crate) async fn insert_onboarding_notification_sqlx(
    db: &mut SqliteConnection,
    n: &OnboardingNotification,
) -> sqlx::Result<()> {
    let encode = |v: &[Value]| {
        serde_json::to_string(v).map_err(|error| sqlx::Error::Encode(Box::new(error)))
    };
    sqlx::query(
        "INSERT INTO project_onboarding_notifications(notification_id,project_id,project_name,root_path,
         branch,commit_oid,summary,captain_handoff,changed_files_json,scripts_json,workflow_skills_json,
         created_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
    )
    .bind(&n.notification_id)
    .bind(&n.project_id)
    .bind(&n.project_name)
    .bind(&n.root_path)
    .bind(&n.branch)
    .bind(&n.commit_oid)
    .bind(&n.summary)
    .bind(&n.captain_handoff)
    .bind(encode(&n.changed_files)?)
    .bind(encode(&n.scripts)?)
    .bind(encode(&n.workflow_skills)?)
    .bind(integer(n.created_ms)?)
    .execute(db)
    .await?;
    Ok(())
}

pub(crate) async fn list_undelivered_onboarding_notifications_sqlx(
    db: &mut SqliteConnection,
) -> sqlx::Result<Vec<OnboardingNotification>> {
    #[allow(clippy::type_complexity)]
    let rows: Vec<(
        String,
        String,
        String,
        String,
        String,
        String,
        String,
        String,
        String,
        String,
        String,
        i64,
    )> = sqlx::query_as(
        "SELECT notification_id,project_id,project_name,root_path,branch,commit_oid,summary,
         captain_handoff,changed_files_json,scripts_json,workflow_skills_json,created_ms
         FROM project_onboarding_notifications WHERE delivered_ms IS NULL ORDER BY created_ms,notification_id",
    )
    .fetch_all(db)
    .await?;
    let decode =
        |raw: &str| serde_json::from_str(raw).map_err(|error| sqlx::Error::Decode(Box::new(error)));
    rows.into_iter()
        .map(
            |(
                notification_id,
                project_id,
                project_name,
                root_path,
                branch,
                commit_oid,
                summary,
                captain_handoff,
                changed_files_json,
                scripts_json,
                workflow_skills_json,
                created_ms,
            )| {
                Ok(OnboardingNotification {
                    notification_id,
                    project_id,
                    project_name,
                    root_path,
                    branch,
                    commit_oid,
                    summary,
                    captain_handoff,
                    changed_files: decode(&changed_files_json)?,
                    scripts: decode(&scripts_json)?,
                    workflow_skills: decode(&workflow_skills_json)?,
                    created_ms: u64::try_from(created_ms)
                        .map_err(|error| sqlx::Error::Decode(Box::new(error)))?,
                })
            },
        )
        .collect()
}

/// Mark only the items actually injected, in the caller's acceptance transaction.
pub(crate) async fn mark_onboarding_notifications_delivered_sqlx(
    db: &mut SqliteConnection,
    ids: &[String],
    now_ms: u64,
) -> sqlx::Result<()> {
    let now_ms = integer(now_ms)?;
    for id in ids {
        sqlx::query(
            "UPDATE project_onboarding_notifications SET delivered_ms=max(created_ms,?2)
             WHERE notification_id=?1 AND delivered_ms IS NULL",
        )
        .bind(id)
        .bind(now_ms)
        .execute(&mut *db)
        .await?;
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

pub(crate) struct ArtifactFile {
    _directory: std::fs::File,
    path: std::path::PathBuf,
    keep: bool,
}

impl ArtifactFile {
    fn publish(root: &Path, name: &str, content: &[u8]) -> std::result::Result<Self, String> {
        use std::io::Write;
        std::str::from_utf8(content).map_err(err)?;
        let (directory, anchored) = artifact_dir(root, true).map_err(err)?;
        let path = anchored.join(name);
        let mut temp = tempfile::NamedTempFile::new_in(anchored).map_err(err)?;
        temp.write_all(content).map_err(err)?;
        temp.as_file().sync_all().map_err(err)?;
        temp.persist_noclobber(&path).map_err(err)?;
        let artifact = Self {
            _directory: directory,
            path,
            keep: false,
        };
        artifact._directory.sync_all().map_err(err)?;
        Ok(artifact)
    }

    pub(crate) fn keep(mut self) {
        self.keep = true;
    }
}

impl Drop for ArtifactFile {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

pub(crate) struct OverflowOwner<'a> {
    pub(crate) scope: Scope,
    pub(crate) conversation_id: &'a str,
    pub(crate) turn_id: &'a str,
    pub(crate) script_id: &'a str,
}

pub(crate) async fn stage_overflow(
    db: &mut SqliteConnection,
    root: &Path,
    owner: OverflowOwner<'_>,
    artifact_id: &str,
    content: Vec<u8>,
    ended_ms: u64,
) -> std::result::Result<ArtifactFile, String> {
    let name = artifact_name(artifact_id)?;
    let total_bytes = integer(content.len()).map_err(err)?;
    // Reserve the receipt before publishing so an existing receipt cannot be overwritten.
    queries::insert_overflow_receipt::Query {
        artifact_id,
        scope: owner.scope.key(),
        conversation_id: owner.conversation_id,
        turn_id: owner.turn_id,
        script_id: Some(owner.script_id),
        relative_path: &name,
        total_bytes,
        created_ms: integer(ended_ms).map_err(err)?,
    }
    .run(db)
    .await
    .map_err(err)?;
    let root = root.to_owned();
    tokio::task::spawn_blocking(move || ArtifactFile::publish(&root, &name, &content))
        .await
        .map_err(err)?
}

pub(crate) async fn read_overflow(
    data_root: std::path::PathBuf,
    artifact_id: String,
    offset: u64,
    limit: u64,
) -> std::result::Result<Option<CodemodeOverflowSlice>, String> {
    let expected = artifact_name(&artifact_id)?;
    let mut db = super::connect_sqlite(&data_root.join("host.sqlite3"), super::Policy::Observation)
        .await
        .map_err(err)?;
    let Some(row) = (queries::get_overflow_receipt::Query {
        artifact_id: &artifact_id,
    })
    .run(&mut db)
    .await
    .map_err(err)?
    else {
        return Ok(None);
    };
    let total = u64::try_from(row.total_bytes).map_err(err)?;
    drop(db);
    tokio::task::spawn_blocking(move || {
        read_artifact(
            &data_root,
            &artifact_id,
            &expected,
            row.relative_path,
            total,
            offset,
            limit,
        )
    })
    .await
    .map_err(err)
    .and_then(|result| result.map(Some))
}

fn read_artifact(
    data_root: &Path,
    artifact_id: &str,
    expected: &str,
    name: String,
    total: u64,
    offset_bytes: u64,
    limit_bytes: u64,
) -> std::result::Result<CodemodeOverflowSlice, String> {
    use std::io::{Read, Seek, SeekFrom};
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
    Ok(CodemodeOverflowSlice {
        artifact_id: artifact_id.to_owned(),
        content: content.to_owned(),
        offset_bytes: offset,
        returned_bytes: returned,
        total_bytes: total,
        truncated: offset + returned < total,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sakti_protocol::{ToolKind, ToolStatus};
    use serde_json::json;

    async fn open_db() -> (tempfile::TempDir, std::path::PathBuf, SqliteConnection) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("host.sqlite3");
        let mut db = super::super::connect_sqlite(&path, super::super::Policy::ServiceStartup)
            .await
            .unwrap();
        install_sqlx(&mut db).await.unwrap();
        (dir, path, db)
    }

    async fn insert_pending_approval(db: &mut SqliteConnection, card: &PendingApprovalCard) {
        assert_eq!(card.status, ApprovalStatus::Pending);
        sqlx::query(
            "INSERT INTO codemode_pending_approvals(approval_id,scope,conversation_id,turn_id,script_id,
             tool_name,title,summary,project,command,cwd,path,diff_preview,paused_line,current_mode,
             can_switch_mode,status,created_ms) VALUES
             (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,'pending',?17)",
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
        .bind(integer(card.created_ms).unwrap())
        .execute(db)
        .await
        .unwrap();
    }

    async fn list_runs(
        db: &mut SqliteConnection,
        scope: Scope,
        turn_id: &str,
    ) -> Vec<CodemodeScriptSummary> {
        activity::queries::list_turn_scripts::Query {
            scope: scope.key(),
            turn_id,
        }
        .run(db)
        .await
        .unwrap()
        .into_iter()
        .map(|row| CodemodeScriptSummary {
            script_id: row.script_id,
            label: None,
            line_count: u32::try_from(row.line_count).unwrap(),
            status: CodemodeScriptStatus::parse(&row.status).unwrap(),
            duration_ms: row.duration_ms.map(|v| u64::try_from(v).unwrap()),
            code: row.code,
            console_output: row.console_output,
            return_preview: row.return_preview,
            error_message: row.error_message,
            error_line: row.error_line.map(|v| u32::try_from(v).unwrap()),
            paused_line: row.paused_line.map(|v| u32::try_from(v).unwrap()),
            overflow_artifact_id: row.overflow_artifact_id,
        })
        .collect()
    }

    fn run(id: &str) -> NewRun<'_> {
        NewRun {
            script_id: id,
            scope: Scope::Worker,
            conversation_id: "conversation",
            turn_id: "turn",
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

    #[tokio::test]
    async fn recovery_parks_only_live_receipts_and_never_replays() {
        let (_dir, _path, mut db) = open_db().await;
        admit_run(&mut db, run("s")).await.unwrap();
        assert_eq!(
            sqlx::query(
                "UPDATE codemode_runs SET paused_line=?2 WHERE script_id=?1 AND status='running'",
            )
            .bind("s")
            .bind(2_i64)
            .execute(&mut db)
            .await
            .unwrap()
            .rows_affected(),
            1
        );
        insert_pending_approval(&mut db, &card("wait")).await;
        let finish = || RunOutcome {
            status: CodemodeScriptStatus::Completed,
            console_output: Some("1"),
            return_preview: Some("2"),
            error_message: None,
            error_line: None,
            overflow_artifact_id: None,
            ended_ms: 11,
        };
        admit_run(&mut db, run("done")).await.unwrap();
        assert!(settle_run(&mut db, "done", finish()).await.unwrap());
        assert!(!settle_run(&mut db, "done", finish()).await.unwrap());
        install_sqlx(&mut db).await.unwrap();
        let runs = list_runs(&mut db, Scope::Worker, "turn").await;
        assert_eq!(runs[0].status, CodemodeScriptStatus::Interrupted);
        assert!(runs[0].duration_ms.is_some());
        assert_eq!(runs[0].paused_line, None);
        assert_eq!(runs[1].status, CodemodeScriptStatus::Completed);
        assert_eq!(runs[1].duration_ms, Some(4));
        assert_eq!(runs[1].console_output.as_deref(), Some("1"));
        assert_eq!(
            approvals::get(&mut db, "wait")
                .await
                .unwrap()
                .unwrap()
                .status,
            ApprovalStatus::Interrupted
        );
        assert!(
            active_pending_approval_for_turn_sqlx(&mut db, Scope::Worker, "turn")
                .await
                .unwrap()
                .is_none()
        );
        install_sqlx(&mut db).await.unwrap();
        assert_eq!(list_runs(&mut db, Scope::Worker, "turn").await, runs);
    }

    #[tokio::test]
    async fn approval_transitions_are_scoped_one_shot_decisions() {
        async fn interrupt_for_conversation(
            db: &mut SqliteConnection,
            scope: Scope,
            conversation_id: &str,
            now_ms: u64,
        ) -> u64 {
            sqlx::query(
                "UPDATE codemode_pending_approvals SET status='interrupted',resolved_ms=max(created_ms,?3)
                 WHERE scope=?1 AND conversation_id=?2 AND status='pending'",
            )
            .bind(scope.key())
            .bind(conversation_id)
            .bind(integer(now_ms).unwrap())
            .execute(db)
            .await
            .unwrap()
            .rows_affected()
        }

        let (_dir, _path, mut db) = open_db().await;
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
            insert_pending_approval(&mut db, &card(id)).await;
            let request = ApprovalDecisionRequest {
                decision,
                mode,
                note: Some("human".into()),
            };
            assert_eq!(
                approvals::resolve(&mut db, id, &request, 9).await.unwrap(),
                Some(expected)
            );
            assert_eq!(
                approvals::resolve(&mut db, id, &request, 12).await.unwrap(),
                None
            );
            assert_eq!(
                approvals::get(&mut db, id).await.unwrap().unwrap().status,
                expected
            );
        }
        let mut locked = card("locked");
        locked.can_switch_mode = false;
        insert_pending_approval(&mut db, &locked).await;
        let req = ApprovalDecisionRequest {
            decision: ApprovalDecision::SwitchMode,
            note: None,
            mode: Some("full_access".into()),
        };
        assert_eq!(
            approvals::resolve(&mut db, "locked", &req, 9)
                .await
                .unwrap(),
            None
        );
        assert_eq!(
            interrupt_for_conversation(&mut db, Scope::Plan, "conversation", 5).await,
            0
        );
        assert_eq!(
            interrupt_for_conversation(&mut db, Scope::Worker, "conversation", 5).await,
            1
        );
        assert_eq!(
            approvals::get(&mut db, "locked")
                .await
                .unwrap()
                .unwrap()
                .status,
            ApprovalStatus::Interrupted
        );
    }

    #[tokio::test]
    async fn store_applies_a_delta_atomically_and_survives_reopen() {
        let (_dir, path, fixture) = open_db().await;
        fixture.close().await.unwrap();
        let open = || super::super::connect_sqlite(&path, super::super::Policy::Worker);
        let mut db = open().await.unwrap();
        let mut tx = db.begin().await.unwrap();
        let initial = BTreeMap::from([("a".into(), json!(1)), ("b".into(), json!(2))]);
        apply_store_delta(&mut tx, Scope::Plan, "c", &initial, &[], 1)
            .await
            .unwrap();
        apply_store_delta(&mut tx, Scope::Worker, "c", &initial, &[], 1)
            .await
            .unwrap();
        tx.commit().await.unwrap();

        let mut tx = db.begin().await.unwrap();
        let modified = BTreeMap::from([("a".into(), json!({"nested":[1,null]}))]);
        apply_store_delta(&mut tx, Scope::Plan, "c", &modified, &["b".into()], 2)
            .await
            .unwrap();
        sqlx::raw_sql(
            "CREATE TEMP TRIGGER fail_second BEFORE INSERT ON codemode_store WHEN NEW.key='y'
             BEGIN SELECT RAISE(ABORT,'fault'); END;",
        )
        .execute(&mut *tx)
        .await
        .unwrap();
        let invalid = BTreeMap::from([("x".into(), json!(1)), ("y".into(), json!(1))]);
        assert!(
            apply_store_delta(&mut tx, Scope::Plan, "c", &invalid, &[], 3)
                .await
                .is_err()
        );
        tx.commit().await.unwrap(); // Even committing the outer tx must not publish the first set.
        db.close().await.unwrap();

        let mut db = open().await.unwrap();
        assert_eq!(
            load_store(&mut db, Scope::Plan, "c").await.unwrap(),
            modified
        );
        assert_eq!(
            load_store(&mut db, Scope::Worker, "c").await.unwrap(),
            initial
        );
        assert!(
            load_store(&mut db, Scope::Plan, "other")
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn turn_projection_includes_scripts_approvals_and_child_receipts() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("activity.sqlite3");
        let mut writer = super::super::connect_sqlite(&path, super::super::Policy::ServiceStartup)
            .await
            .unwrap();
        install_sqlx(&mut writer).await.unwrap();
        activity::install_sqlx(&mut writer).await.unwrap();
        let mut reader = super::super::connect_sqlite(&path, super::super::Policy::Observation)
            .await
            .unwrap();
        admit_run(&mut writer, run("s")).await.unwrap();
        // Scripts with no inner tools must remain visible, not disappear with an empty calls list.
        let empty = activity::read_sqlx(&mut reader, Scope::Worker, "turn", true)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(empty.started_ms, 7);
        assert!(empty.calls.is_empty());
        assert_eq!(empty.scripts[0].line_count, 2);

        let ordinal = activity::start_child(
            &mut writer,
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
        .await
        .unwrap()
        .unwrap();
        sqlx::query(
            "INSERT INTO subagent_runs(id,parent_scope,parent_id,parent_ordinal,preset,arguments,title,
             task,status,started_ms) VALUES('sub','worker','turn',?1,'explore','{}','look','read','running',10)",
        )
        .bind(i64::from(ordinal))
        .execute(&mut writer)
        .await
        .unwrap();
        let pending = card("wait");
        insert_pending_approval(&mut writer, &pending).await;
        approvals::set_pending(&mut writer, Scope::Worker.key(), "turn", ordinal, true)
            .await
            .unwrap();
        let snapshot = activity::read_sqlx(&mut reader, Scope::Worker, "turn", true)
            .await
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
        let idle = activity::read_sqlx(&mut reader, Scope::Worker, "turn", false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(idle.calls[0].status, ToolStatus::Interrupted);
        activity::settle_child(
            &mut writer,
            Scope::Worker,
            "turn",
            ordinal,
            false,
            20,
            Some("ok"),
        )
        .await
        .unwrap();
        let done = activity::read_sqlx(&mut reader, Scope::Worker, "turn", true)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(done.calls[0].status, ToolStatus::Completed);
        assert_eq!(done.calls[0].duration_ms, Some(20));
        assert_eq!(done.calls[0].detail_preview.as_deref(), Some("ok"));
        assert!(
            activity::read_sqlx(&mut reader, Scope::Verify, "turn", true)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn overflow_file_is_retained_only_after_receipt_commit() {
        let (root, _path, mut db) = open_db().await;
        let owner = || OverflowOwner {
            scope: Scope::Worker,
            conversation_id: "chat",
            turn_id: "turn",
            script_id: "script",
        };
        let mut tx = db.begin().await.unwrap();
        let artifact = stage_overflow(
            &mut tx,
            root.path(),
            owner(),
            "output",
            b"first".to_vec(),
            1,
        )
        .await
        .unwrap();
        tx.rollback().await.unwrap();
        drop(artifact);
        assert!(!root.path().join("codemode-artifacts/output.txt").exists());
        assert!(
            read_overflow(root.path().to_owned(), "output".into(), 0, 40)
                .await
                .unwrap()
                .is_none()
        );

        let mut tx = db.begin().await.unwrap();
        let artifact = stage_overflow(
            &mut tx,
            root.path(),
            owner(),
            "output",
            b"second".to_vec(),
            2,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        artifact.keep();
        assert_eq!(
            read_overflow(root.path().to_owned(), "output".into(), 0, 40)
                .await
                .unwrap()
                .unwrap()
                .content,
            "second"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn overflow_slices_respect_utf8_and_never_follow_or_overwrite_paths() {
        use std::os::unix::fs::symlink;

        async fn save(
            db: &mut SqliteConnection,
            data_root: &Path,
            artifact_id: &str,
            content: &[u8],
        ) -> std::result::Result<String, String> {
            let name = artifact_name(artifact_id)?;
            // A missing file does not free a previously receipted ID for reuse.
            let reserved: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM codemode_overflow_artifacts WHERE artifact_id=?1)",
            )
            .bind(artifact_id)
            .fetch_one(&mut *db)
            .await
            .map_err(err)?;
            if reserved {
                return Err("artifact ID already recorded".into());
            }
            let artifact = ArtifactFile::publish(data_root, &name, content)?;
            queries::insert_overflow_receipt::Query {
                artifact_id,
                scope: Scope::Worker.key(),
                conversation_id: "c",
                turn_id: "t",
                script_id: None,
                relative_path: &name,
                total_bytes: integer(content.len()).map_err(err)?,
                created_ms: 3,
            }
            .run(db)
            .await
            .map_err(err)?;
            artifact.keep();
            Ok(artifact_id.to_owned())
        }

        let (root, _path, mut db) = open_db().await;
        let read = |id: &str, off, n| read_overflow(root.path().to_owned(), id.to_owned(), off, n);
        assert!(read("missing", 0, 1).await.unwrap().is_none());
        assert!(save(&mut db, root.path(), "../escape", b"x").await.is_err());
        assert!(read("../escape", 0, 1).await.is_err());

        let outside = tempfile::tempdir().unwrap();
        let dir = root.path().join("codemode-artifacts");
        symlink(outside.path(), &dir).unwrap();
        assert!(save(&mut db, root.path(), "bad", b"x").await.is_err());
        assert!(!outside.path().join("bad.txt").exists());
        std::fs::remove_file(&dir).unwrap();

        let content = "a€水😀xyz";
        assert_eq!(
            save(&mut db, root.path(), "one", content.as_bytes())
                .await
                .unwrap(),
            "one"
        );
        assert!(
            save(&mut db, root.path(), "one", b"overwrite")
                .await
                .is_err()
        );
        let slice = read("one", 2, 5).await.unwrap().unwrap(); // inside €; do not split 😀 at right
        assert_eq!(
            (slice.offset_bytes, slice.returned_bytes, slice.total_bytes),
            (4, 3, 14)
        );
        assert_eq!(slice.content, "水");
        assert!(slice.truncated);
        let tail = read("one", 7, u64::MAX).await.unwrap().unwrap();
        assert_eq!(tail.content, "😀xyz");
        assert!(!tail.truncated);
        let eof = read("one", u64::MAX, u64::MAX).await.unwrap().unwrap();
        assert_eq!(
            (eof.offset_bytes, eof.returned_bytes, eof.truncated),
            (14, 0, false)
        );
        save(&mut db, root.path(), "large", &vec![b'x'; 100_000])
            .await
            .unwrap();
        assert_eq!(
            read("large", 0, u64::MAX)
                .await
                .unwrap()
                .unwrap()
                .returned_bytes,
            MAX_SLICE_BYTES
        );

        let file = dir.join("one.txt");
        let target = outside.path().join("secret");
        std::fs::write(&target, content).unwrap();
        std::fs::remove_file(&file).unwrap();
        assert!(
            save(
                &mut db,
                root.path(),
                "one",
                b"replace missing file under prior receipt",
            )
            .await
            .is_err()
        );
        assert!(!file.exists());
        std::fs::hard_link(&target, &file).unwrap();
        assert!(read("one", 0, 20).await.is_err());
        std::fs::remove_file(&file).unwrap();
        symlink(&target, &file).unwrap();
        assert!(read("one", 0, 20).await.is_err());
        assert!(
            save(&mut db, root.path(), "one", b"overwrite")
                .await
                .is_err()
        );
        assert_eq!(std::fs::read_to_string(&target).unwrap(), content);
        sqlx::query("UPDATE codemode_overflow_artifacts SET relative_path='../secret'")
            .execute(&mut db)
            .await
            .unwrap();
        assert!(read("one", 0, 1).await.is_err());
    }

    #[tokio::test]
    async fn onboarding_handoff_is_bounded_and_delivered_only_once() {
        let (_dir, _path, mut db) = open_db().await;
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
        insert_onboarding_notification_sqlx(&mut db, &n)
            .await
            .unwrap();
        n.notification_id = "oversize".into();
        n.captain_handoff.push('x');
        assert!(
            insert_onboarding_notification_sqlx(&mut db, &n)
                .await
                .is_err()
        );
        let seen = list_undelivered_onboarding_notifications_sqlx(&mut db)
            .await
            .unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].captain_handoff.len(), 16_384);
        assert_eq!(seen[0].changed_files, n.changed_files);
        assert_eq!(seen[0].scripts, n.scripts);
        assert_eq!(seen[0].workflow_skills, n.workflow_skills);
        let mut tx = db.begin().await.unwrap();
        mark_onboarding_notifications_delivered_sqlx(&mut tx, &["n".into()], 3)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        assert!(
            list_undelivered_onboarding_notifications_sqlx(&mut db)
                .await
                .unwrap()
                .is_empty()
        );
    }
}
