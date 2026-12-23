use super::{
    Error, Result, canonical,
    wire::{
        AttemptDetail, AttemptSummary, Blocker, MissionBlockers, Permission, Preparation, Run,
        SliceAttempts, Source,
    },
};
use crate::{
    db,
    lifecycle_contract::WorkerState,
    work_slices::store::{Lookup, Published, Snapshot, lookup_sqlx},
};
use reylo::sqlx::{self, Connection as _, SqliteConnection};
use sakti_protocol::AgentSelection;
use serde::de::DeserializeOwned;
use std::path::PathBuf;

/// One deferred, read-only snapshot, including lookup of the accepted graph.
/// No worker open/reconcile, CREATE flag, migration or filesystem inspection of trees.
pub(super) async fn read<T>(
    root: PathBuf,
    project: impl AsyncFnOnce(&mut SqliteConnection) -> Result<T>,
) -> Result<T> {
    let file = root.join("host.sqlite3");
    if !tokio::fs::symlink_metadata(&file)
        .await
        .is_ok_and(|meta| meta.is_file())
    {
        return Err(Error::Store);
    }
    let mut db = db::connect_sqlite(&file, db::Policy::Observation).await?;
    let mut tx = db.begin().await?;
    let result = project(&mut tx).await?;
    tx.commit().await?;
    Ok(result)
}

async fn graph(db: &mut SqliteConnection, mid: &str) -> Result<Option<Snapshot>> {
    match lookup_sqlx(db, mid).await? {
        Lookup::MissingMission => Err(Error::MissingMission),
        Lookup::MissingBuild => Ok(None),
        Lookup::Found(snapshot) => Ok(Some(snapshot)),
    }
}

fn field<T: DeserializeOwned>(raw: String) -> Result<T> {
    serde_json::from_value(serde_json::Value::String(raw)).map_err(|_| Error::Store)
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

struct Entry {
    summary: AttemptSummary,
    preparation_error: Option<&'static str>,
    worker_error: Option<&'static str>,
    retiring: bool,
}

/// Derived from Published, never from a client-supplied build or project ID.
struct Slice<'a> {
    build: &'a str,
    id: String,
    project: String,
    title: String,
    reservation: Option<String>,
}

impl<'a> Slice<'a> {
    fn new(build: &'a str, published: Published) -> Result<Self> {
        let declaration = published.slice();
        if !canonical(&declaration.project_id) {
            return Err(Error::Store);
        }
        Ok(Self {
            build,
            id: declaration.id,
            title: declaration.title,
            project: declaration.project_id,
            reservation: published.attempt.map(|a| a.attempt_id),
        })
    }

    fn find(build: &'a str, slices: Vec<Published>, sid: &str) -> Result<Self> {
        let published = slices
            .into_iter()
            .find(|s| s.slice().id == sid)
            .ok_or(Error::MissingSlice)?;
        Self::new(build, published)
    }

    async fn current(&self, db: &mut SqliteConnection) -> Result<Option<Entry>> {
        let binding: Option<(String, String, bool)> = sqlx::query_as(
            "SELECT x.attempt_id, x.project_id, w.attempt_id IS NOT NULL
             FROM lifecycle_current_workers x LEFT JOIN lifecycle_worker_attempts w
               USING(build_id,slice_id,project_id,attempt_id)
             WHERE x.build_id=? AND x.slice_id=?",
        )
        .bind(self.build)
        .bind(&self.id)
        .fetch_optional(&mut *db)
        .await?;
        let id = match &binding {
            Some((id, project, true)) if project == &self.project => Some(id.as_str()),
            Some(_) => return Err(Error::Store),
            None => self.reservation.as_deref(),
        };
        match id {
            Some(id) => self.entry(db, id).await?.map(Some).ok_or(Error::Store),
            None => Ok(None),
        }
    }

    // One identity drives both joins: older attempts never inherit a replacement's
    // preparation, error, control or receipt, even when the slice ID is reused.
    async fn entry(&self, db: &mut SqliteConnection, aid: &str) -> Result<Option<Entry>> {
        if !canonical(aid) {
            return Err(Error::Store);
        }
        type Evidence = (
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            bool,
            bool,
        );
        let row: Option<Evidence> = sqlx::query_as(
            "WITH key(build_id,slice_id,project_id,attempt_id) AS (VALUES(?1,?2,?3,?4))
             SELECT a.state,a.error_code,w.state,w.error_code,i.attempt_id IS NOT NULL,
                    coalesce(k.intent IN ('retry','cancel'),0)
             FROM key
             LEFT JOIN slice_attempts a USING(build_id,slice_id,project_id,attempt_id)
             LEFT JOIN lifecycle_worker_attempts w USING(build_id,slice_id,project_id,attempt_id)
             LEFT JOIN lifecycle_integrations i USING(build_id,slice_id,project_id,attempt_id)
             LEFT JOIN worker_control k ON k.attempt_id=w.attempt_id
             WHERE a.attempt_id IS NOT NULL OR w.attempt_id IS NOT NULL",
        )
        .bind(self.build)
        .bind(&self.id)
        .bind(&self.project)
        .bind(aid)
        .fetch_optional(db)
        .await?;
        let Some((preparation, preparation_error, worker, worker_error, integrated, retiring)) =
            row
        else {
            return Ok(None);
        };
        let preparation_state = preparation.map(field).transpose()?;
        let preparation_error = preparation_error.map(code);
        let worker_state = worker.map(field).transpose()?;
        let worker_error = worker_error.map(code);
        if integrated && worker_state != Some(WorkerState::Completed) {
            return Err(Error::Store);
        }
        Ok(Some(Entry {
            summary: AttemptSummary {
                attempt_id: aid.to_owned(),
                preparation_state,
                worker_state,
                error_code: worker_error.or(preparation_error),
                integrated,
            },
            preparation_error,
            worker_error,
            retiring,
        }))
    }

    async fn conflict(&self, db: &mut SqliteConnection, aid: &str) -> Result<bool> {
        // Explicit retry supersedes conflict. A Leader notice does not establish the current operation.
        Ok(sqlx::query_scalar(
            "SELECT q.state='conflict' AND r.previous IS NULL
             FROM wi_operations q LEFT JOIN wi_retries r ON r.previous=q.operation_id
             WHERE q.build_id=? AND q.slice_id=? AND q.project_id=? AND q.attempt_id=?
             ORDER BY q.seq DESC LIMIT 1",
        )
        .bind(self.build)
        .bind(&self.id)
        .bind(&self.project)
        .bind(aid)
        .fetch_optional(db)
        .await?
        .unwrap_or(false))
    }

    async fn pending(&self, db: &mut SqliteConnection, aid: &str) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS(
                SELECT 1 FROM worker_live_actions
                WHERE attempt_id=?1 AND automatic=0 AND decision IS NULL
             ) OR EXISTS(
                SELECT 1 FROM worker_control k
                JOIN lifecycle_worker_attempts w USING(attempt_id)
                JOIN worker_permissions p USING(attempt_id,permission_id)
                JOIN worker_runs r USING(attempt_id,operation_id)
                WHERE k.attempt_id=?1 AND w.state='waiting_permission'
                  AND p.decision IS NULL AND p.applied_by IS NULL AND k.intent IS NULL
                  AND r.generation=(SELECT max(generation) FROM worker_runs WHERE attempt_id=?1)
             )",
        )
        .bind(aid)
        .fetch_one(db)
        .await?)
    }

    async fn reason(
        &self,
        db: &mut SqliteConnection,
        entry: &Entry,
    ) -> Result<Option<(Source, &'static str)>> {
        use WorkerState::*;
        let row = &entry.summary;
        if row.integrated || entry.retiring || row.worker_state == Some(Cancelled) {
            return Ok(None);
        }
        if row.worker_state == Some(Completed) {
            return Ok(self
                .conflict(db, &row.attempt_id)
                .await?
                .then_some((Source::Integration, "integration_conflict")));
        }
        if matches!(row.worker_state, Some(Running | WaitingPermission))
            && self.pending(db, &row.attempt_id).await?
        {
            return Ok(Some((Source::Permission, "permission_required")));
        }
        let worker = match row.worker_state {
            Some(Failed | NeedsAttention) => Some(entry.worker_error.unwrap_or("needs_attention")),
            Some(Interrupted) => Some(entry.worker_error.unwrap_or("resume_required")),
            Some(Paused) => Some("worker_paused"),
            Some(Running | Starting | Pausing | WaitingPermission) => return Ok(None),
            _ => None,
        };
        if let Some(reason) = worker {
            return Ok(Some((Source::Worker, reason)));
        }
        Ok(
            (row.preparation_state == Some(Preparation::NeedsAttention)).then_some((
                Source::Preparation,
                entry.preparation_error.unwrap_or("needs_attention"),
            )),
        )
    }
}

pub(super) async fn blockers(db: &mut SqliteConnection, mid: String) -> Result<MissionBlockers> {
    let graph = graph(db, &mid).await?;
    let mut result = MissionBlockers {
        mission_id: mid,
        build_id: None,
        blockers: Vec::new(),
    };
    if let Some(graph) = graph {
        for item in graph.slices {
            let slice = Slice::new(&graph.build_id, item)?;
            if let Some(entry) = slice.current(db).await?
                && let Some((source, code)) = slice.reason(db, &entry).await?
            {
                result.blockers.push(Blocker {
                    slice_id: slice.id,
                    title: slice.title,
                    attempt_id: Some(entry.summary.attempt_id),
                    source,
                    code,
                });
            }
        }
        result.build_id = Some(graph.build_id);
    }
    Ok(result)
}

pub(super) async fn history(
    db: &mut SqliteConnection,
    mid: String,
    sid: String,
    cursor: Option<&str>,
    limit: usize,
) -> Result<SliceAttempts> {
    let graph = graph(db, &mid).await?.ok_or(Error::MissingSlice)?;
    let slice = Slice::find(&graph.build_id, graph.slices, &sid)?;
    let current = slice.current(db).await?.map(|entry| entry.summary);
    // A cursor can become current between pages, but it must still belong to
    // this exact slice. Its UUID is an ordering key, never a creation time.
    if let Some(id) = cursor
        && slice.entry(db, id).await?.is_none()
    {
        return Err(Error::Invalid);
    }
    let ids: Vec<String> = sqlx::query_scalar(
        "WITH ids AS (
            SELECT attempt_id FROM lifecycle_worker_attempts
              WHERE build_id=?1 AND slice_id=?2 AND project_id=?3 AND attempt_id>?4
            UNION
            SELECT attempt_id FROM slice_attempts
              WHERE build_id=?1 AND slice_id=?2 AND project_id=?3 AND attempt_id>?4
         )
         SELECT attempt_id FROM ids WHERE attempt_id IS NOT ?5 ORDER BY attempt_id LIMIT ?6",
    )
    .bind(&graph.build_id)
    .bind(&sid)
    .bind(&slice.project)
    .bind(cursor.unwrap_or(""))
    .bind(current.as_ref().map(|row| row.attempt_id.as_str()))
    .bind(i64::try_from(limit + 1).map_err(|_| Error::Invalid)?)
    .fetch_all(&mut *db)
    .await?;
    let mut previous = Vec::with_capacity(limit.min(ids.len()));
    for id in ids.iter().take(limit) {
        previous.push(slice.entry(db, id).await?.ok_or(Error::Store)?.summary);
    }
    let next_cursor = if ids.len() > limit {
        Some(previous.last().ok_or(Error::Store)?.attempt_id.clone())
    } else {
        None
    };
    Ok(SliceAttempts {
        mission_id: mid,
        build_id: graph.build_id,
        slice_id: sid,
        current,
        previous,
        next_cursor,
    })
}

async fn selection(
    db: &mut SqliteConnection,
    aid: &str,
) -> Result<(Option<String>, Option<String>)> {
    let row: Option<(Option<String>,)> = sqlx::query_as(
        "SELECT CASE WHEN length(CAST(selection_json AS BLOB))<=65536
                 THEN selection_json END FROM worker_control WHERE attempt_id=?",
    )
    .bind(aid)
    .fetch_optional(db)
    .await?;
    let Some((raw,)) = row else {
        return Ok((None, None));
    };
    let saved: AgentSelection =
        serde_json::from_str(raw.as_deref().ok_or(Error::Store)?).map_err(|_| Error::Store)?;
    let raw = raw.ok_or(Error::Store)?;
    // Serde alone accepts positional arrays and missing optional fields. Only
    // return the two requested values from an actual frozen selection.
    if serde_json::to_value(&saved).map_err(|_| Error::Store)?
        != serde_json::from_str::<serde_json::Value>(&raw).map_err(|_| Error::Store)?
    {
        return Err(Error::Store);
    }
    let config = saved.configuration;
    if !matches!(
        config.agent_id.as_str(),
        "mistral-vibe" | "pi" | "codex" | "antigravity"
    ) || config.model.as_deref().is_some_and(|m| {
        m.is_empty()
            || m.len() > 256
            || m != m.trim()
            || m.chars().any(char::is_control)
            || m.starts_with('/')
            || m.starts_with("~/")
            || m.contains("://")
            || m.contains('\\')
            || m.split('/').any(|part| matches!(part, "." | ".."))
    }) {
        return Err(Error::Store);
    }
    Ok((Some(config.agent_id), config.model))
}

async fn latest_run(db: &mut SqliteConnection, aid: &str) -> Result<Option<Run>> {
    let row: Option<(i64, String, Option<String>)> = sqlx::query_as(
        "SELECT generation,dispatch,error_code FROM worker_runs
         WHERE attempt_id=? ORDER BY generation DESC LIMIT 1",
    )
    .bind(aid)
    .fetch_optional(db)
    .await?;
    let Some((generation, dispatch, error)) = row else {
        return Ok(None);
    };
    let generation = u64::try_from(generation).map_err(|_| Error::Store)?;
    if generation == 0 {
        return Err(Error::Store);
    }
    Ok(Some(Run {
        generation,
        dispatch: field(dispatch)?,
        error_code: error.map(code),
    }))
}

async fn permission(db: &mut SqliteConnection, aid: &str) -> Result<Option<Permission>> {
    // Conflicting decisions in one generation have no reliable chronology.
    let rows: Vec<(i64, bool, Option<String>)> = sqlx::query_as(
        "WITH permissions AS (
           SELECT attempt_id,operation_id,decision,0 AS active
             FROM worker_permissions WHERE attempt_id=?1
           UNION ALL
           SELECT attempt_id,operation_id,decision,disposition='open'
             FROM worker_action_requests WHERE attempt_id=?1 AND automatic=0
         )
         SELECT DISTINCT r.generation,p.active,p.decision
           FROM permissions p JOIN worker_runs r USING(attempt_id,operation_id)
           WHERE r.attempt_id=?1 ORDER BY r.generation DESC,p.active DESC LIMIT 2",
    )
    .bind(aid)
    .fetch_all(db)
    .await?;
    let mut rows = rows.into_iter();
    let Some((generation, active, decision)) = rows.next() else {
        return Ok(None);
    };
    let generation = u64::try_from(generation).map_err(|_| Error::Store)?;
    let decision = decision.map(field).transpose()?;
    if let Some((other, status, _)) = rows.next()
        && (generation, active) == (u64::try_from(other).map_err(|_| Error::Store)?, status)
    {
        return Ok(None);
    }
    Ok(Some(Permission { decision }))
}

pub(super) async fn detail(
    db: &mut SqliteConnection,
    mid: String,
    sid: String,
    aid: &str,
) -> Result<AttemptDetail> {
    let graph = graph(db, &mid).await?.ok_or(Error::MissingSlice)?;
    let slice = Slice::find(&graph.build_id, graph.slices, &sid)?;
    let attempt = slice
        .entry(db, aid)
        .await?
        .ok_or(Error::MissingAttempt)?
        .summary;
    // Only the exact scoped lifecycle row permits attaching evidence by its
    // globally unique ID. A reservation alone never borrows another session.
    let ((agent_id, model), latest_run, latest_permission) = if attempt.worker_state.is_some() {
        (
            selection(db, aid).await?,
            latest_run(db, aid).await?,
            permission(db, aid).await?,
        )
    } else {
        ((None, None), None, None)
    };
    Ok(AttemptDetail {
        mission_id: mid,
        build_id: graph.build_id,
        slice_id: sid,
        attempt,
        agent_id,
        model,
        latest_run,
        latest_permission,
    })
}
