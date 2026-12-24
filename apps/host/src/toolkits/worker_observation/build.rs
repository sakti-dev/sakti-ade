//! Build Worker evidence: the accepted Work Slice graph plus the Worker journals.
//!
//! Reading reuses the same role-owned projections the rest of the Host reads
//! (`work_slices::store::lookup_sqlx`, `lifecycle_*`, `worker_*`,
//! `work_slice_takeovers`, `toolkit_worker_reports`). Nothing here mirrors a
//! second state machine, opens a Worker, reconciles preparation, or writes.
use crate::work_slices::store::{Lookup, lookup_sqlx};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reylo::sqlx::{self, SqliteConnection};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

/// Absolute paths never leave the Host in an observation result.
const MAX_SUMMARY: usize = 512;
/// The observable logical Worker identity is not the raw Slice ID: two Missions
/// may declare the same one. It is a deterministic digest of the Mission and
/// Slice, so it survives retries, model switches and Leader takeovers.
const WORKER_PREFIX: &str = "w";
const WORKER_DIGEST: usize = 16;

pub(super) fn worker_id(mission: &str, slice: &str) -> String {
    let digest = Sha256::digest(format!("sakti-worker\0{mission}\0{slice}").as_bytes());
    format!(
        "{WORKER_PREFIX}{}",
        URL_SAFE_NO_PAD.encode(&digest[..WORKER_DIGEST])
    )
}

pub(super) struct Slice {
    /// The opaque logical Worker identity.
    pub(super) worker: String,
    /// The Work Slice identity inside its accepted Mission graph.
    pub(super) slice: String,
    pub(super) mission: String,
    pub(super) build: String,
    pub(super) project: String,
    pub(super) title: String,
    pub(super) slice_state: String,
    pub(super) reservation: Option<String>,
    pub(super) reservation_error: Option<String>,
    pub(super) retired: bool,
}

/// Every slice the accepted graph still declares, including pending ones.
pub(super) async fn slices(
    db: &mut SqliteConnection,
    missions: &[String],
) -> sqlx::Result<Vec<Slice>> {
    let mut out = Vec::new();
    for mission in missions {
        let Lookup::Found(snapshot) = lookup_sqlx(&mut *db, mission).await? else {
            continue;
        };
        for published in snapshot.slices {
            let declaration = published.slice();
            let worker = worker_id(mission, &declaration.id);
            out.push(Slice {
                worker,
                slice: declaration.id,
                mission: mission.clone(),
                build: snapshot.build_id.clone(),
                project: declaration.project_id,
                title: declaration.title,
                slice_state: published.state,
                reservation: published.attempt.as_ref().map(|a| a.attempt_id.clone()),
                reservation_error: published.attempt.and_then(|a| a.error_code),
                retired: published.retired,
            });
        }
    }
    Ok(out)
}

pub(super) struct Evidence {
    pub(super) attempt: String,
    pub(super) state: Option<String>,
    pub(super) error_code: Option<String>,
    pub(super) intent: Option<String>,
    pub(super) safe: bool,
    pub(super) run_error: Option<String>,
    pub(super) integrated: bool,
    pub(super) takeover: Option<String>,
    pub(super) started_ms: Option<i64>,
    pub(super) last_activity_ms: Option<i64>,
    pub(super) approval_pending: bool,
    pub(super) notice: Option<String>,
}

pub(super) type Key = (String, String);

/// One row per current Worker attempt, keyed by `(build_id, slice_id)`.
pub(super) async fn evidence(
    db: &mut SqliteConnection,
    builds: &[String],
) -> sqlx::Result<HashMap<Key, Evidence>> {
    if builds.is_empty() {
        return Ok(HashMap::new());
    }
    type Row = (
        String,
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<i64>,
        Option<String>,
        bool,
        Option<String>,
        Option<i64>,
        Option<i64>,
        bool,
        Option<String>,
    );
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT x.build_id,x.slice_id,x.attempt_id,w.state,w.error_code,k.intent,k.safe,
                r.error_code,i.attempt_id IS NOT NULL,t.state,
                act.started_ms,act.ended_ms,
                EXISTS(SELECT 1 FROM worker_action_requests p
                       WHERE p.attempt_id=x.attempt_id AND p.disposition='open'
                         AND p.decision IS NULL)
                OR EXISTS(SELECT 1 FROM worker_permissions p
                       WHERE p.attempt_id=x.attempt_id AND p.decision IS NULL),
                (SELECT n.kind FROM worker_leader_notices n
                 WHERE n.attempt_id=x.attempt_id AND n.state IN ('queued','dispatching')
                 ORDER BY n.sequence DESC LIMIT 1)
         FROM lifecycle_current_workers x
         LEFT JOIN lifecycle_worker_attempts w
           USING(attempt_id,build_id,slice_id,project_id)
         LEFT JOIN worker_control k USING(attempt_id)
         LEFT JOIN worker_runs r ON r.attempt_id=x.attempt_id AND r.generation=(
             SELECT max(generation) FROM worker_runs WHERE attempt_id=x.attempt_id)
         LEFT JOIN lifecycle_integrations i ON i.build_id=x.build_id AND i.slice_id=x.slice_id
         LEFT JOIN work_slice_takeovers t ON t.build_id=x.build_id AND t.slice_id=x.slice_id
         LEFT JOIN (SELECT rr.attempt_id,min(ar.started_ms) AS started_ms,
                           max(coalesce(ar.ended_ms,ar.started_ms)) AS ended_ms
                    FROM worker_activity_runs ar JOIN worker_runs rr USING(operation_id)
                    GROUP BY rr.attempt_id) act ON act.attempt_id=x.attempt_id
         WHERE x.build_id IN (SELECT value FROM json_each(?1))",
    )
    .bind(json!(builds).to_string())
    .fetch_all(&mut *db)
    .await?;
    let mut out = HashMap::with_capacity(rows.len());
    for (
        build,
        slice,
        attempt,
        state,
        error_code,
        intent,
        safe,
        run_error,
        integrated,
        takeover,
        started_ms,
        ended_ms,
        approval_pending,
        notice,
    ) in rows
    {
        out.insert(
            (build, slice),
            Evidence {
                attempt,
                state,
                error_code,
                intent,
                safe: safe != Some(0),
                run_error,
                integrated,
                takeover,
                started_ms,
                last_activity_ms: ended_ms.or(started_ms),
                approval_pending,
                notice,
            },
        );
    }
    Ok(out)
}

/// Pending pre-dispatch provider retries for these Worker attempts, keyed by the
/// attempt that owns the retried turn.
pub(super) async fn retries(
    db: &mut SqliteConnection,
    attempts: &[String],
) -> sqlx::Result<HashMap<String, super::Retry>> {
    let mut ids = attempts.to_vec();
    ids.sort();
    ids.dedup();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows: Vec<(String, i64, i64, String, String)> = sqlx::query_as(
        "SELECT conversation,attempt_number,not_before_ms,state,failure_code
         FROM dispatch_retries
         WHERE scope='worker' AND state IN ('scheduled','claimed','parked')
           AND conversation IN (SELECT value FROM json_each(?1))
         ORDER BY seq",
    )
    .bind(json!(ids).to_string())
    .fetch_all(&mut *db)
    .await?;
    let mut out = HashMap::new();
    for (attempt, attempt_number, not_before_ms, state, failure_code) in rows {
        out.insert(
            attempt,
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

/// Provider and model already chosen for this attempt, when the Host knows it.
pub(super) async fn selection(
    db: &mut SqliteConnection,
    attempt: &str,
) -> sqlx::Result<Option<(String, Option<String>)>> {
    let raw: Option<Option<String>> = sqlx::query_scalar(
        "SELECT coalesce((SELECT m.selection FROM worker_runs r
             LEFT JOIN worker_operation_models m USING(operation_id)
             WHERE r.attempt_id=?1 AND r.dispatch='dispatched'
             ORDER BY r.generation DESC LIMIT 1),k.selection_json)
         FROM worker_control k WHERE k.attempt_id=?1",
    )
    .bind(attempt)
    .fetch_optional(&mut *db)
    .await?;
    Ok(raw.flatten().and_then(|raw| decode_selection(&raw)))
}

/// The latest tool the Worker was observed running or finishing.
pub(super) async fn progress(
    db: &mut SqliteConnection,
    attempt: &str,
) -> sqlx::Result<Option<Value>> {
    let row: Option<(String, Option<String>, String)> = sqlx::query_as(
        "SELECT t.kind,t.path,t.status FROM worker_activity_tools t
         JOIN worker_activity_runs ar USING(operation_id)
         JOIN worker_runs rr USING(operation_id)
         WHERE rr.attempt_id=? ORDER BY ar.started_ms DESC,t.ordinal DESC LIMIT 1",
    )
    .bind(attempt)
    .fetch_optional(&mut *db)
    .await?;
    Ok(row.map(|(kind, path, status)| {
        let mut value = json!({"kind":kind,"status":status});
        if let Some(path) = path.filter(|p| !p.starts_with('/') && p.len() <= MAX_SUMMARY) {
            value["path"] = json!(path);
        }
        value
    }))
}

/// The durable report of this exact attempt, independent of its preview.
///
/// The second element names the boundary the text came from, so a terminal
/// preview is never presented as a submitted report.
pub(super) async fn report(
    db: &mut SqliteConnection,
    attempt: &str,
) -> sqlx::Result<Option<(String, &'static str)>> {
    let stored: Option<String> = sqlx::query_scalar(
        "SELECT f.report FROM toolkit_worker_reports f JOIN worker_runs r USING(operation_id)
         WHERE r.attempt_id=? ORDER BY r.generation DESC LIMIT 1",
    )
    .bind(attempt)
    .fetch_optional(&mut *db)
    .await?;
    if let Some(text) = stored.as_deref().and_then(report_text) {
        return Ok(Some((text, "report")));
    }
    let output: Option<String> = sqlx::query_scalar(
        "SELECT r.output FROM worker_runs r WHERE r.attempt_id=?
         ORDER BY r.generation DESC LIMIT 1",
    )
    .bind(attempt)
    .fetch_optional(&mut *db)
    .await?;
    Ok(output
        .filter(|text| !text.is_empty())
        .map(|text| (text, "partial_output")))
}

/// The actual cause the Host recorded for this attempt: the failing run's own
/// error first, then the attempt's settled lifecycle code.
pub(super) fn diagnostic(evidence: &Evidence) -> Option<&str> {
    evidence
        .run_error
        .as_deref()
        .or(evidence.error_code.as_deref())
}

fn report_text(raw: &str) -> Option<String> {
    match serde_json::from_str::<Value>(raw) {
        Ok(Value::Object(map)) => map
            .get("report")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .filter(|text| !text.is_empty()),
        Ok(Value::String(text)) if !text.is_empty() => Some(text),
        _ => None,
    }
}

fn decode_selection(raw: &str) -> Option<(String, Option<String>)> {
    let value: Value = serde_json::from_str(raw).ok()?;
    let agent = value["configuration"]["agent_id"].as_str()?;
    Some((
        agent.to_owned(),
        value["configuration"]["model"].as_str().map(str::to_owned),
    ))
}

/// One normalized observation state, derived only from durable evidence.
pub(super) fn state(
    slice: &Slice,
    evidence: Option<&Evidence>,
    retry: Option<&super::Retry>,
) -> &'static str {
    let Some(evidence) = evidence else {
        return match slice.slice_state.as_str() {
            "needs_attention" => "blocked",
            "preparing" => "preparing",
            "prepared" => "ready",
            _ if slice.reservation.is_none() => "queued",
            _ => "ready",
        };
    };
    if evidence.takeover.as_deref() == Some("active") {
        return "leader_takeover";
    }
    match evidence.state.as_deref() {
        None => "unknown",
        Some("completed") => "completed",
        Some("failed") => "failed",
        Some("interrupted") => "interrupted",
        Some("cancelled") => "cancelled",
        Some("needs_attention") => "blocked",
        Some("waiting_permission") => "waiting_for_approval",
        Some(state) => {
            if evidence.approval_pending {
                "waiting_for_approval"
            } else if evidence.notice.as_deref() == Some("worker_help_requested") {
                "waiting_for_input"
            } else if retry.is_some() {
                "retrying"
            } else if evidence.intent.as_deref() == Some("pause") && evidence.safe {
                "pausing"
            } else {
                match state {
                    "prepared" => "ready",
                    "starting" => "starting",
                    "running" => "running",
                    "pausing" => "pausing",
                    "paused" => "paused",
                    _ => "unknown",
                }
            }
        }
    }
}

pub(super) fn active(state: &str) -> bool {
    !matches!(state, "completed" | "failed" | "interrupted" | "cancelled")
}

/// A blocker is a code plus already-bounded Host evidence, never raw journal text.
pub(super) fn blocker(slice: &Slice, evidence: Option<&Evidence>, state: &str) -> Option<Value> {
    if state == "waiting_for_approval" {
        return Some(json!({"code":"approval_required"}));
    }
    if let Some(notice) = evidence.and_then(|e| e.notice.as_deref()) {
        return Some(json!({"code":match notice {
            "worker_help_requested" => "help_requested",
            _ => "worker_blocked",
        }}));
    }
    let code = evidence
        .and_then(diagnostic)
        .map(str::to_owned)
        .or_else(|| slice.reservation_error.clone())?;
    // An unknown provider error is never reflected verbatim.
    Some(json!({"code":known_code(&code)}))
}

/// Mirrors the existing `workers::attempt_details` error allowlist.
pub(super) fn known_code(code: &str) -> &'static str {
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
        .find(|known| *known == code)
        .unwrap_or("needs_attention")
}

/// Integration state stays distinct from Worker completion.
pub(super) fn integration(evidence: Option<&Evidence>) -> Value {
    match evidence {
        None => Value::Null,
        Some(e) if e.integrated => json!("integrated"),
        Some(_) => json!("pending"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slice(state: &str, reservation: Option<&str>, error: Option<&str>) -> Slice {
        Slice {
            worker: worker_id("m", "api"),
            slice: "api".into(),
            mission: "m".into(),
            build: "b".into(),
            project: "p".into(),
            title: "API".into(),
            slice_state: state.into(),
            reservation: reservation.map(str::to_owned),
            reservation_error: error.map(str::to_owned),
            retired: false,
        }
    }

    fn evidence(state: &str) -> Evidence {
        Evidence {
            attempt: "a".into(),
            state: Some(state.into()),
            error_code: None,
            intent: None,
            safe: true,
            run_error: None,
            integrated: false,
            takeover: None,
            started_ms: None,
            last_activity_ms: None,
            approval_pending: false,
            notice: None,
        }
    }

    fn retry() -> super::super::Retry {
        super::super::Retry {
            attempt_number: 2,
            not_before_ms: 1,
            state: "scheduled".into(),
            failure_code: "startup_busy".into(),
        }
    }

    #[test]
    fn identity_is_stable_opaque_and_mission_scoped() {
        let id = worker_id("m1", "api");
        assert_eq!(id, worker_id("m1", "api"));
        assert_ne!(id, worker_id("m2", "api"));
        assert_ne!(id, "api");
        assert!(id.len() <= 64 && id.starts_with('w'));
        assert!(
            id.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        );
    }

    #[test]
    fn states_come_from_durable_evidence_only() {
        assert_eq!(state(&slice("pending", None, None), None, None), "queued");
        assert_eq!(
            state(&slice("preparing", None, None), None, None),
            "preparing"
        );
        assert_eq!(
            state(&slice("prepared", Some("a"), None), None, None),
            "ready"
        );
        assert_eq!(
            state(
                &slice("needs_attention", Some("a"), Some("auth_required")),
                None,
                None
            ),
            "blocked"
        );
        assert_eq!(
            state(
                &slice("prepared", Some("a"), None),
                Some(&evidence("running")),
                None
            ),
            "running"
        );
        assert_eq!(
            state(
                &slice("prepared", Some("a"), None),
                Some(&evidence("waiting_permission")),
                None
            ),
            "waiting_for_approval"
        );
        // A live approval outranks a stale retry row; a retry outranks "running".
        let mut pending = evidence("running");
        pending.approval_pending = true;
        assert_eq!(
            state(
                &slice("prepared", Some("a"), None),
                Some(&pending),
                Some(&retry())
            ),
            "waiting_for_approval"
        );
        assert_eq!(
            state(
                &slice("prepared", Some("a"), None),
                Some(&evidence("running")),
                Some(&retry())
            ),
            "retrying"
        );
        // A takeover is visible as its own active state, not as Worker progress.
        let mut takeover = evidence("running");
        takeover.takeover = Some("active".into());
        assert_eq!(
            state(&slice("prepared", Some("a"), None), Some(&takeover), None),
            "leader_takeover"
        );
        // A missing lifecycle row is unknown, never "completed".
        assert_eq!(
            state(
                &slice("prepared", Some("a"), None),
                Some(&Evidence {
                    state: None,
                    ..evidence("prepared")
                }),
                None
            ),
            "unknown"
        );
    }

    #[test]
    fn unknown_errors_are_not_reflected() {
        assert_eq!(known_code("sk-secret-leak"), "needs_attention");
        assert_eq!(known_code("auth_required"), "auth_required");
        let s = slice("needs_attention", Some("a"), Some("sk-secret-leak"));
        assert_eq!(
            blocker(&s, None, "blocked"),
            Some(json!({"code":"needs_attention"}))
        );
        assert_eq!(blocker(&slice("pending", None, None), None, "queued"), None);
        assert_eq!(
            blocker(&s, None, "waiting_for_approval"),
            Some(json!({"code":"approval_required"}))
        );
    }

    #[test]
    fn reports_prefer_the_durable_text_over_its_wrapper() {
        assert_eq!(
            report_text(r#"{"report":"finding\n","evidence":[]}"#).as_deref(),
            Some("finding\n")
        );
        assert_eq!(report_text(r#"{"evidence":[]}"#), None);
        assert_eq!(report_text("plain"), None);
        assert_eq!(
            decode_selection(
                r#"{"profile_id":null,"configuration":{"agent_id":"pi","model":"m","options":{"x":"y"}}}"#
            ),
            Some(("pi".into(), Some("m".into())))
        );
        assert_eq!(decode_selection("{}"), None);
    }

    #[test]
    fn completion_and_integration_are_separate_facts() {
        let mut done = evidence("completed");
        done.integrated = false;
        assert_eq!(integration(Some(&done)), json!("pending"));
        done.integrated = true;
        assert_eq!(integration(Some(&done)), json!("integrated"));
        assert_eq!(integration(None), Value::Null);
        assert!(active("running") && active("queued") && !active("completed"));
    }
}
