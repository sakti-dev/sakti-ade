use super::{
    Error, Result, canonical,
    wire::{
        AttemptDetail, AttemptSummary, Blocker, MissionBlockers, Permission, Preparation, Run,
        SliceAttempts, Source,
    },
};
use crate::{
    lifecycle_contract::WorkerState,
    work_slices::store::{Lookup, Published, Snapshot, lookup},
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use sakti_protocol::AgentSelection;
use serde::de::DeserializeOwned;
use std::{path::PathBuf, time::Duration};

/// One deferred, read-only snapshot, including lookup of the accepted graph.
/// No worker open/reconcile, CREATE flag, migration or filesystem inspection of trees.
pub(super) async fn read<T: Send + 'static>(
    root: PathBuf,
    project: impl FnOnce(&Connection) -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(move || {
        let file = root.join("host.sqlite3");
        if !file.symlink_metadata().is_ok_and(|meta| meta.is_file()) {
            return Err(Error::Store);
        }
        let mut db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(Duration::from_secs(2))?;
        let tx = db.transaction()?;
        let result = project(&tx)?;
        tx.commit()?;
        Ok(result)
    })
    .await
    .map_err(|_| Error::Store)?
}

fn graph(db: &Connection, mid: &str) -> Result<Option<Snapshot>> {
    match lookup(db, mid)? {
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
    db: &'a Connection,
    build: &'a str,
    id: String,
    project: String,
    title: String,
    reservation: Option<String>,
}

impl<'a> Slice<'a> {
    fn new(db: &'a Connection, build: &'a str, published: Published) -> Result<Self> {
        let declaration = published.slice();
        if !canonical(&declaration.project_id) {
            return Err(Error::Store);
        }
        Ok(Self {
            db,
            build,
            id: declaration.id,
            title: declaration.title,
            project: declaration.project_id,
            reservation: published.attempt.map(|a| a.attempt_id),
        })
    }

    fn find(db: &'a Connection, build: &'a str, slices: Vec<Published>, sid: &str) -> Result<Self> {
        let published = slices
            .into_iter()
            .find(|s| s.slice().id == sid)
            .ok_or(Error::MissingSlice)?;
        Self::new(db, build, published)
    }

    fn current(&self) -> Result<Option<Entry>> {
        let binding = self
            .db
            .query_row(
                "SELECT x.attempt_id, x.project_id, w.attempt_id IS NOT NULL
             FROM lifecycle_current_workers x LEFT JOIN lifecycle_worker_attempts w
               USING(build_id,slice_id,project_id,attempt_id)
             WHERE x.build_id=? AND x.slice_id=?",
                params![self.build, self.id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, bool>(2)?,
                    ))
                },
            )
            .optional()?;
        let id = match &binding {
            Some((id, project, true)) if project == &self.project => Some(id.as_str()),
            Some(_) => return Err(Error::Store),
            None => self.reservation.as_deref(),
        };
        id.map(|id| self.entry(id)?.ok_or(Error::Store)).transpose()
    }

    // One identity drives both joins: older attempts never inherit a replacement's
    // preparation, error, control or receipt, even when the slice ID is reused.
    fn entry(&self, aid: &str) -> Result<Option<Entry>> {
        if !canonical(aid) {
            return Err(Error::Store);
        }
        let mut statement = self.db.prepare_cached(
            "WITH key(build_id,slice_id,project_id,attempt_id) AS (VALUES(?1,?2,?3,?4))
             SELECT a.state,a.error_code,w.state,w.error_code,i.attempt_id IS NOT NULL,
                    coalesce(k.intent IN ('retry','cancel'),0)
             FROM key
             LEFT JOIN slice_attempts a USING(build_id,slice_id,project_id,attempt_id)
             LEFT JOIN lifecycle_worker_attempts w USING(build_id,slice_id,project_id,attempt_id)
             LEFT JOIN lifecycle_integrations i USING(build_id,slice_id,project_id,attempt_id)
             LEFT JOIN worker_control k ON k.attempt_id=w.attempt_id
             WHERE a.attempt_id IS NOT NULL OR w.attempt_id IS NOT NULL",
        )?;
        let mut rows = statement.query(params![self.build, self.id, self.project, aid])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let preparation_state = row.get::<_, Option<String>>(0)?.map(field).transpose()?;
        let preparation_error = row.get::<_, Option<String>>(1)?.map(code);
        let worker_state = row.get::<_, Option<String>>(2)?.map(field).transpose()?;
        let worker_error = row.get::<_, Option<String>>(3)?.map(code);
        let integrated = row.get(4)?;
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
            retiring: row.get(5)?,
        }))
    }

    fn conflict(&self, aid: &str) -> Result<bool> {
        // Same authority as wi_current: explicit retry supersedes conflict;
        // a Leader notice on its own proves nothing about the current operation.
        Ok(self
            .db
            .query_row(
                "SELECT q.state='conflict' AND r.previous IS NULL
             FROM wi_operations q LEFT JOIN wi_retries r ON r.previous=q.operation_id
             WHERE q.build_id=? AND q.slice_id=? AND q.project_id=? AND q.attempt_id=?
             ORDER BY q.seq DESC LIMIT 1",
                params![self.build, self.id, self.project, aid],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or(false))
    }

    fn pending(&self, aid: &str) -> Result<bool> {
        Ok(self.db.query_row(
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
            [aid],
            |row| row.get(0),
        )?)
    }

    fn reason(&self, entry: &Entry) -> Result<Option<(Source, &'static str)>> {
        use WorkerState::*;
        let row = &entry.summary;
        if row.integrated || entry.retiring || row.worker_state == Some(Cancelled) {
            return Ok(None);
        }
        if row.worker_state == Some(Completed) {
            return Ok(self
                .conflict(&row.attempt_id)?
                .then_some((Source::Integration, "integration_conflict")));
        }
        if matches!(row.worker_state, Some(Running | WaitingPermission))
            && self.pending(&row.attempt_id)?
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

pub(super) fn blockers(db: &Connection, mid: String) -> Result<MissionBlockers> {
    let graph = graph(db, &mid)?;
    let mut result = MissionBlockers {
        mission_id: mid,
        build_id: None,
        blockers: Vec::new(),
    };
    if let Some(graph) = graph {
        for item in graph.slices {
            let slice = Slice::new(db, &graph.build_id, item)?;
            if let Some(entry) = slice.current()?
                && let Some((source, code)) = slice.reason(&entry)?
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

pub(super) fn history(
    db: &Connection,
    mid: String,
    sid: String,
    cursor: Option<&str>,
    limit: usize,
) -> Result<SliceAttempts> {
    let graph = graph(db, &mid)?.ok_or(Error::MissingSlice)?;
    let slice = Slice::find(db, &graph.build_id, graph.slices, &sid)?;
    let current = slice.current()?.map(|entry| entry.summary);
    // A cursor can become current between pages, but it must still belong to
    // this exact slice. Its UUID is an ordering key, never a creation time.
    if let Some(id) = cursor
        && slice.entry(id)?.is_none()
    {
        return Err(Error::Invalid);
    }
    let ids = db
        .prepare(
            "WITH ids AS (
            SELECT attempt_id FROM lifecycle_worker_attempts
              WHERE build_id=?1 AND slice_id=?2 AND project_id=?3 AND attempt_id>?4
            UNION
            SELECT attempt_id FROM slice_attempts
              WHERE build_id=?1 AND slice_id=?2 AND project_id=?3 AND attempt_id>?4
         )
         SELECT attempt_id FROM ids WHERE attempt_id IS NOT ?5 ORDER BY attempt_id LIMIT ?6",
        )?
        .query_map(
            params![
                graph.build_id,
                sid,
                slice.project,
                cursor.unwrap_or(""),
                current.as_ref().map(|row| row.attempt_id.as_str()),
                limit + 1
            ],
            |row| row.get::<_, String>(0),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut previous = Vec::with_capacity(limit.min(ids.len()));
    for id in ids.iter().take(limit) {
        previous.push(slice.entry(id)?.ok_or(Error::Store)?.summary);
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

fn selection(db: &Connection, aid: &str) -> Result<(Option<String>, Option<String>)> {
    let raw = db
        .query_row(
            "SELECT CASE WHEN length(CAST(selection_json AS BLOB))<=65536
                 THEN selection_json END FROM worker_control WHERE attempt_id=?",
            [aid],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    let Some(raw) = raw else {
        return Ok((None, None));
    };
    let saved: AgentSelection = serde_json::from_str(&raw).map_err(|_| Error::Store)?;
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

fn latest_run(db: &Connection, aid: &str) -> Result<Option<Run>> {
    let mut q = db.prepare(
        "SELECT generation,dispatch,error_code FROM worker_runs
         WHERE attempt_id=? ORDER BY generation DESC LIMIT 1",
    )?;
    let mut rows = q.query([aid])?;
    let Some(r) = rows.next()? else {
        return Ok(None);
    };
    let generation = r.get(0)?;
    if generation == 0 {
        return Err(Error::Store);
    }
    Ok(Some(Run {
        generation,
        dispatch: field(r.get(1)?)?,
        error_code: r.get::<_, Option<String>>(2)?.map(code),
    }))
}

fn permission(db: &Connection, aid: &str) -> Result<Option<Permission>> {
    // A run may have many v11 requests. A still-open request follows settled
    // requests. Without that evidence, conflicting decisions within one
    // generation have no reliable chronology. Do not invent a latest answer.
    let mut q = db.prepare(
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
    )?;
    let mut rows = q.query([aid])?;
    let Some(first) = rows.next()? else {
        return Ok(None);
    };
    let key = (first.get::<_, u64>(0)?, first.get::<_, bool>(1)?);
    let decision = first.get::<_, Option<String>>(2)?.map(field).transpose()?;
    if let Some(other) = rows.next()?
        && key == (other.get::<_, u64>(0)?, other.get::<_, bool>(1)?)
    {
        return Ok(None);
    }
    Ok(Some(Permission { decision }))
}

pub(super) fn detail(
    db: &Connection,
    mid: String,
    sid: String,
    aid: &str,
) -> Result<AttemptDetail> {
    let graph = graph(db, &mid)?.ok_or(Error::MissingSlice)?;
    let slice = Slice::find(db, &graph.build_id, graph.slices, &sid)?;
    let attempt = slice.entry(aid)?.ok_or(Error::MissingAttempt)?.summary;
    // Only the exact scoped lifecycle row permits attaching evidence by its
    // globally unique ID. A reservation alone never borrows another session.
    let ((agent_id, model), latest_run, latest_permission) = if attempt.worker_state.is_some() {
        (
            selection(db, aid)?,
            latest_run(db, aid)?,
            permission(db, aid)?,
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
