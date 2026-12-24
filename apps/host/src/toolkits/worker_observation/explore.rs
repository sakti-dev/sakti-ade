//! Explore and general subagent evidence: the child owner's own journals.
//!
//! `subagent_runs` is the logical child, `subagent_attempts` is one execution.
//! Reading never reopens, resumes or reaps a child and never touches its
//! completion delivery state; a finished run stays readable across restarts.
use reylo::sqlx::{self, SqliteConnection};
use serde_json::{Value, json};
use std::collections::HashMap;

const MAX_RUNS: i64 = 128;
const MAX_DETAIL: usize = 1024;

pub(super) struct Run {
    pub(super) id: String,
    pub(super) preset: String,
    pub(super) title: String,
    pub(super) status: String,
    pub(super) attempt: String,
    pub(super) attempt_state: Option<String>,
    pub(super) blocker: Option<String>,
    pub(super) started_ms: i64,
    pub(super) ended_ms: Option<i64>,
    pub(super) selection: Option<String>,
    /// True when a Mission explicitly linked this Worker and pinned `attempt`.
    /// The link, never the caller, names the one execution that is observed.
    pub(super) pinned: bool,
}

/// The runs this caller owns: its own turn, or an earlier turn of the same
/// conversation. The parent scope key keeps a Captain from seeing a Leader's
/// children and vice versa. A cancelled assignment is still its owner's
/// evidence, so it is never hidden from the terminal list.
pub(super) async fn runs(
    db: &mut SqliteConnection,
    parent_scope: &str,
    parent: &str,
    conversation: &str,
) -> sqlx::Result<Vec<Run>> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT r.id,r.preset,r.title,r.status,a.current_attempt,x.state,x.blocker,
                r.started_ms,r.ended_ms,a.selection_json
         FROM subagent_runs r JOIN subagent_assignments a ON a.child_id=r.id
         LEFT JOIN subagent_attempts x ON x.attempt_id=a.current_attempt
         WHERE r.parent_scope=?1 AND (r.parent_id=?2 OR a.parent_conversation=?3)
         ORDER BY r.started_ms DESC,r.id LIMIT ?4",
    )
    .bind(parent_scope)
    .bind(parent)
    .bind(conversation)
    .bind(MAX_RUNS)
    .fetch_all(&mut *db)
    .await?;
    Ok(rows.into_iter().map(to_run).collect())
}

/// One run, looked up by its own identity rather than through the list window.
/// An older Worker therefore stays readable even beyond the list bound.
pub(super) async fn run(
    db: &mut SqliteConnection,
    parent_scope: &str,
    parent: &str,
    conversation: &str,
    worker: &str,
) -> sqlx::Result<Option<Run>> {
    let row: Option<Row> = sqlx::query_as(
        "SELECT r.id,r.preset,r.title,r.status,a.current_attempt,x.state,x.blocker,
                r.started_ms,r.ended_ms,a.selection_json
         FROM subagent_runs r JOIN subagent_assignments a ON a.child_id=r.id
         LEFT JOIN subagent_attempts x ON x.attempt_id=a.current_attempt
         WHERE r.id=?4 AND r.parent_scope=?1 AND (r.parent_id=?2 OR a.parent_conversation=?3)",
    )
    .bind(parent_scope)
    .bind(parent)
    .bind(conversation)
    .bind(worker)
    .fetch_optional(&mut *db)
    .await?;
    Ok(row.map(to_run))
}

type Row = (
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    i64,
    Option<i64>,
    String,
);

fn to_run(
    (
        id,
        preset,
        title,
        status,
        attempt,
        attempt_state,
        blocker,
        started_ms,
        ended_ms,
        selection,
    ): Row,
) -> Run {
    Run {
        id,
        preset,
        title,
        status,
        attempt,
        attempt_state,
        blocker,
        started_ms,
        ended_ms,
        selection: Some(selection),
        pinned: false,
    }
}

/// Mission-linked Explore evidence, read across the Captain boundary.
///
/// `mission_explore_reports` is the explicit grant: a Mission names the exact
/// Explore Worker and the one attempt it pinned. Only a completed pinned
/// attempt answers, so a link can never borrow a newer run's progress, and an
/// older store without the table simply has no linked evidence.
pub(super) async fn linked_runs(
    db: &mut SqliteConnection,
    mission: &str,
) -> sqlx::Result<Vec<Run>> {
    linked(db, mission, None).await
}

pub(super) async fn linked_run(
    db: &mut SqliteConnection,
    mission: &str,
    worker: &str,
) -> sqlx::Result<Option<Run>> {
    Ok(linked(db, mission, Some(worker)).await?.into_iter().next())
}

async fn linked(
    db: &mut SqliteConnection,
    mission: &str,
    worker: Option<&str>,
) -> sqlx::Result<Vec<Run>> {
    if !links_installed(db).await? {
        return Ok(Vec::new());
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT r.id,r.preset,r.title,r.status,e.attempt_id,x.state,x.blocker,
                r.started_ms,r.ended_ms,a.selection_json
         FROM mission_explore_reports e
         JOIN subagent_runs r ON r.id=e.worker_id
         JOIN subagent_assignments a ON a.child_id=r.id
         JOIN subagent_attempts x ON x.attempt_id=e.attempt_id AND x.child_id=r.id
              AND x.state='completed'
         WHERE e.mission_id=?1 AND r.preset='explore' AND (?2 IS NULL OR e.worker_id=?2)
         ORDER BY r.started_ms DESC,r.id LIMIT ?3",
    )
    .bind(mission)
    .bind(worker)
    .bind(MAX_RUNS)
    .fetch_all(&mut *db)
    .await?;
    Ok(rows
        .into_iter()
        .map(to_run)
        .map(|run| Run {
            pinned: true,
            ..run
        })
        .collect())
}

/// The link boundary is additive: the table may not exist on an older store.
async fn links_installed(db: &mut SqliteConnection) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema
             WHERE name='mission_explore_reports' AND type='table')",
    )
    .fetch_one(db)
    .await
}

pub(super) fn state(run: &Run) -> &'static str {
    match run.attempt_state.as_deref() {
        Some("executing") if run.status == "running" => "running",
        Some("admitted") => "starting",
        Some("completed") => "completed",
        Some("pre_offer") => "interrupted",
        Some("ambiguous") => "failed",
        Some("cancelled") => "cancelled",
        Some("executing") => "interrupted",
        _ => match run.status.as_str() {
            "running" => "starting",
            "completed" => "completed",
            "failed" => "failed",
            "interrupted" => "interrupted",
            _ => "unknown",
        },
    }
}

pub(super) fn active(state: &str) -> bool {
    !matches!(state, "completed" | "failed" | "interrupted" | "cancelled")
}

/// The Host-written blocker text, bounded, never a transcript replay.
pub(super) fn blocker(run: &Run, state: &str) -> Option<Value> {
    match state {
        "failed" => Some(json!({"code":"child_failed"})),
        "interrupted" => Some(json!({"code":"child_interrupted"})),
        "cancelled" => Some(json!({"code":"child_cancelled"})),
        _ => run
            .blocker
            .as_deref()
            .filter(|text| !text.trim().is_empty())
            .map(|text| json!({"code":"child_blocked","detail":clip(text)})),
    }
}

fn clip(text: &str) -> String {
    if text.len() <= MAX_DETAIL {
        return text.to_owned();
    }
    let mut end = MAX_DETAIL;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// The text the child's own attempt durable wrote. Reading is pinned to one
/// attempt, so a newer attempt never answers an older cursor.
///
/// `subagent_attempts.final_report` is the exact final report when the Host has
/// persisted one; the older `reply` column stays a labelled partial source so a
/// preview is never presented as a completed report.
pub(super) async fn report_for(
    db: &mut SqliteConnection,
    child: &str,
    attempt: &str,
) -> sqlx::Result<Option<(String, &'static str)>> {
    let final_report: Option<String> = if installed(db).await? {
        sqlx::query_scalar(
            "SELECT final_report FROM subagent_attempts WHERE attempt_id=? AND child_id=?",
        )
        .bind(attempt)
        .bind(child)
        .fetch_optional(&mut *db)
        .await?
        .flatten()
    } else {
        None
    };
    if let Some(text) = final_report.filter(|text| !text.is_empty()) {
        return Ok(Some((text, "report")));
    }
    let reply: Option<String> =
        sqlx::query_scalar("SELECT reply FROM subagent_attempts WHERE attempt_id=? AND child_id=?")
            .bind(attempt)
            .bind(child)
            .fetch_optional(&mut *db)
            .await?;
    Ok(reply
        .filter(|text| !text.is_empty())
        .map(|text| (text, "partial")))
}

/// The report boundary is additive: the column may not exist on an older store.
async fn installed(db: &mut SqliteConnection) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('subagent_attempts') WHERE name='final_report')",
    )
    .fetch_one(db)
    .await
}

/// The report of the run's current attempt.
pub(super) async fn report(
    db: &mut SqliteConnection,
    run: &Run,
) -> sqlx::Result<Option<(String, &'static str)>> {
    report_for(db, &run.id, &run.attempt).await
}

/// Progress is the bounded tail of the attempt's partial reply.
pub(super) async fn progress(db: &mut SqliteConnection, run: &Run) -> sqlx::Result<Option<Value>> {
    let reply: Option<String> =
        sqlx::query_scalar("SELECT reply FROM subagent_attempts WHERE attempt_id=?")
            .bind(&run.attempt)
            .fetch_optional(&mut *db)
            .await?;
    Ok(reply
        .filter(|text| !text.trim().is_empty())
        .map(|text| json!({"preview":tail(&text,MAX_DETAIL),"truncated":text.len()>MAX_DETAIL})))
}

fn tail(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut start = text.len() - max;
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    text[start..].to_owned()
}

/// Pending pre-dispatch provider retries for these child runs, keyed by child.
pub(super) async fn retries(
    db: &mut SqliteConnection,
    children: &[String],
) -> sqlx::Result<HashMap<String, super::Retry>> {
    let mut ids = children.to_vec();
    ids.sort();
    ids.dedup();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows: Vec<(String, i64, i64, String, String)> = sqlx::query_as(
        "SELECT conversation,attempt_number,not_before_ms,state,failure_code
         FROM dispatch_retries
         WHERE scope='subagent' AND state IN ('scheduled','claimed','parked')
           AND conversation IN (SELECT value FROM json_each(?1))
         ORDER BY seq",
    )
    .bind(json!(ids).to_string())
    .fetch_all(&mut *db)
    .await?;
    let mut out = HashMap::new();
    for (child, attempt_number, not_before_ms, state, failure_code) in rows {
        out.insert(
            child,
            super::Retry {
                attempt_number,
                not_before_ms,
                state,
                failure_code,
            },
        );
    }
    Ok(out)
}

pub(super) fn selection(run: &Run) -> Option<(String, Option<String>)> {
    let value: Value = serde_json::from_str(run.selection.as_deref()?).ok()?;
    Some((
        value["configuration"]["agent_id"].as_str()?.to_owned(),
        value["configuration"]["model"].as_str().map(str::to_owned),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(attempt_state: Option<&str>, status: &str) -> Run {
        Run {
            id: "child".into(),
            preset: "explore".into(),
            title: "Trace the API".into(),
            status: status.into(),
            attempt: "attempt".into(),
            attempt_state: attempt_state.map(str::to_owned),
            blocker: None,
            started_ms: 10,
            ended_ms: None,
            selection: None,
            pinned: false,
        }
    }

    #[test]
    fn attempt_state_and_logical_status_disagree_safely() {
        assert_eq!(state(&run(Some("executing"), "running")), "running");
        assert_eq!(state(&run(Some("admitted"), "running")), "starting");
        assert_eq!(state(&run(Some("executing"), "interrupted")), "interrupted");
        assert_eq!(state(&run(Some("ambiguous"), "running")), "failed");
        assert_eq!(state(&run(Some("pre_offer"), "interrupted")), "interrupted");
        assert_eq!(state(&run(Some("completed"), "failed")), "completed");
        assert_eq!(state(&run(None, "failed")), "failed");
        assert_eq!(state(&run(None, "weird")), "unknown");
        assert!(active("starting") && active("running") && !active("failed"));
    }

    #[test]
    fn bounded_tail_stays_on_a_character_boundary() {
        let text = "é".repeat(MAX_DETAIL);
        let cut = tail(&text, MAX_DETAIL - 3);
        assert!(cut.len() <= MAX_DETAIL - 3);
        assert!(text.ends_with(&cut));
        assert_eq!(tail("short", 64), "short");
        assert_eq!(clip(&"é".repeat(MAX_DETAIL)).len(), MAX_DETAIL);
    }
}
