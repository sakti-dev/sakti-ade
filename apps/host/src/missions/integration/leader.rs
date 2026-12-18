//! The provider dispatch boundary is the committed "dispatching" transition.
//! A successful handling receipt and consuming the diff outbox are inseparable.
use super::{
    Error, LeaderPort, Res, Service, Stop, stopping,
    store::{self, Build},
    valid,
};
use crate::{builds::directory::Dir, lifecycle_contract::BuildKey};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use sakti_protocol::AgentSelection;
use sakti_runtime_contract::prompts;
use sakti_runtime_contract::{
    DispatchState, RunErrorCode, RunFailure, RunPort, RunPurpose, RunRequest,
};
use std::{path::PathBuf, sync::Arc};
use tokio::sync::mpsc;
use uuid::Uuid;

#[derive(Clone)]
pub(crate) struct Notice {
    pub(crate) event_id: String,
    pub(crate) build: BuildKey,
    pub(crate) project_id: String,
    pub(crate) kind: String,
    pub(crate) source_id: String,
    pub(crate) selection: AgentSelection,
}

/// Supply plan.harness.run.clone(): the same managed no-tools policy and
/// configuration as Specify, never the Worker executor or a mutable preference.
pub(crate) fn production(root: PathBuf, run: RunPort) -> LeaderPort {
    Arc::new(move |notice, stop| {
        let data_dir = root.clone();
        let run = run.clone();
        Box::pin(async move {
            let unavailable = |_| RunFailure {
                code: RunErrorCode::Unavailable,
                dispatch: DispatchState::NotDispatched,
            };
            let base = data_dir.join("leader-cwd");
            let name = Uuid::new_v4().to_string();
            let dir = Dir::walk(&base, true).map_err(unavailable)?;
            let _owned = dir.reserve(&name).map_err(unavailable)?;
            let cwd = base.join(name);
            let prompt = format!(
                "Acknowledge this confirmed Mission incident. It may already be resolved. \
                 Do not execute, restart, or authorize work. Event facts: {}",
                serde_json::json!({ "event_id": notice.event_id, "build": notice.build,
                    "project_id": notice.project_id, "kind": notice.kind, "source_id": notice.source_id })
            );
            let request = RunRequest {
                attempt_id: notice.event_id,
                selection: notice.selection,
                data_dir,
                cwd: cwd.clone(),
                purpose: RunPurpose::Specify,
                instructions: prompts::with_common(prompts::INCIDENT),
                history: Vec::new(),
                prompt,
            };
            let (tx, mut rx) = mpsc::channel(16);
            let (result, ()) = tokio::join!(run(request, tx, stop), async {
                while rx.recv().await.is_some() {}
            },);
            // Never recursively clean a provider directory containing unknown data.
            let _ = std::fs::remove_dir(cwd);
            result.map(|_| ())
        })
    })
}

pub(super) fn enqueue(
    c: &Connection,
    build: &Build,
    project: &str,
    kind: &str,
    source: &str,
) -> Res<()> {
    let event = Uuid::new_v4().to_string();
    let selection = serde_json::to_string(&build.selection).map_err(|_| Error::Storage)?;
    c.execute(
        "INSERT INTO lifecycle_leader_events(event_id,build_id,project_id,kind,source_id)
         VALUES(?,?,?,?,?)",
        params![event, build.key.build_id, project, kind, source],
    )?;
    c.execute(
        "INSERT INTO wi_delivery(event_id,mission_id,revision,selection_json,state)
         VALUES(?,?,?,?,'queued')",
        params![
            event,
            build.key.mission_id,
            build.key.spec_revision,
            selection
        ],
    )?;
    Ok(())
}

fn ingest(tx: &Connection) -> Res<()> {
    // A recovered incident remains a fact. Never relabel it to fit a new Build.
    let mut q = tx.prepare(
        "SELECT i.incident_id,i.mission_id,i.project_id,i.build_id FROM mission_diff_pending_wakes w
         JOIN mission_diff_incidents i USING(incident_id)
         JOIN mission_delivery_gate g USING(mission_id,build_id)
         JOIN build_authorizations b USING(mission_id,build_id)
         JOIN build_members m USING(build_id,project_id)
         WHERE b.state='ready' AND m.state='ready' AND g.approved_revision=b.revision
           AND g.spec_revision=b.revision AND NOT EXISTS (
             SELECT 1 FROM lifecycle_leader_events e
             WHERE e.kind='diff_unavailable' AND e.source_id=i.incident_id)
         ORDER BY w.sequence LIMIT 16"
    )?;
    let rows = q
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (source, mission, project, bid) in rows {
        let Some(build) = store::audit(tx, &bid)? else {
            continue;
        };
        if !valid(&source)
            || build.key.mission_id != mission
            || !build.members.iter().any(|m| m.id == project)
        {
            continue;
        }
        store::seed(tx, &bid)?;
        enqueue(tx, &build, &project, "diff_unavailable", &source)?;
    }
    Ok(())
}

pub(super) fn claim(db: &mut Connection) -> Res<Option<Notice>> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    ingest(&tx)?;
    let next = tx
        .query_row(
            "SELECT e.event_id,e.build_id,d.mission_id,d.revision,e.project_id,e.kind,
                e.source_id,d.selection_json FROM wi_delivery d
           JOIN lifecycle_leader_events e USING(event_id)
           JOIN lifecycle_state s USING(build_id)
           JOIN mission_delivery_gate g USING(mission_id,build_id)
          WHERE s.resume_required=0 AND d.state IN ('queued','not_dispatched')
            AND d.tries<2 AND g.spec_revision=d.revision AND g.approved_revision=d.revision
          ORDER BY d.seq LIMIT 1",
            [],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    BuildKey {
                        build_id: r.get(1)?,
                        mission_id: r.get(2)?,
                        spec_revision: r.get(3)?,
                    },
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                ))
            },
        )
        .optional()?;
    let Some((event_id, build, project_id, kind, source_id, raw)) = next else {
        let notice = claim_worker(&tx)?;
        tx.commit()?;
        return Ok(notice);
    };
    let selection = serde_json::from_str(&raw).map_err(|_| Error::Storage)?;
    let current = store::audit(&tx, &build.build_id)?.ok_or(Error::Stale)?;
    if !valid(&event_id)
        || !valid(&source_id)
        || current.key != build
        || selection != current.selection
        || !current.members.iter().any(|m| m.id == project_id)
    {
        return Err(Error::Stale);
    }
    if tx.execute(
        "UPDATE wi_delivery SET state='dispatching',tries=tries+1,prior_failure=reason,reason=NULL
         WHERE event_id=? AND state IN ('queued','not_dispatched') AND tries<2",
        [&event_id],
    )? != 1
    {
        return Err(Error::Stale);
    }
    tx.commit()?;
    Ok(Some(Notice {
        event_id,
        build,
        project_id,
        kind,
        source_id,
        selection,
    }))
}

fn claim_worker(tx: &Connection) -> Res<Option<Notice>> {
    if !tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='worker_leader_notices' AND type='table')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(None);
    }
    let next = tx
        .query_row(
            "SELECT n.event_id,w.build_id,w.project_id,n.kind,n.attempt_id
         FROM worker_leader_notices n
         JOIN lifecycle_current_workers x USING(attempt_id)
         JOIN lifecycle_worker_attempts w USING(attempt_id,build_id,slice_id,project_id)
         JOIN lifecycle_state s USING(build_id)
         LEFT JOIN worker_user_pauses p USING(attempt_id)
         WHERE n.state='queued' AND s.phase='build' AND s.resume_required=0
           AND (n.kind='worker_help_requested' OR
                (w.state IN ('failed','needs_attention')
                 AND (p.attempt_id IS NULL OR w.error_code='reap_unconfirmed')))
         ORDER BY n.sequence LIMIT 1",
            [],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            },
        )
        .optional()?;
    let Some((event_id, build_id, project_id, kind, source_id)) = next else {
        return Ok(None);
    };
    let build = store::audit(tx, &build_id)?;
    let authorized = build
        .as_ref()
        .is_some_and(|b| b.members.iter().any(|m| m.id == project_id))
        && valid(&source_id)
        && valid(&event_id);
    let state = if authorized {
        "dispatching"
    } else {
        "unavailable"
    };
    if tx.execute(
        "UPDATE worker_leader_notices SET state=? WHERE event_id=? AND state='queued'",
        params![state, event_id],
    )? != 1
    {
        return Err(Error::Stale);
    }
    Ok(build.filter(|_| authorized).map(|build| Notice {
        event_id,
        build: build.key,
        project_id,
        kind,
        source_id,
        selection: build.selection,
    }))
}

fn reason(code: RunErrorCode) -> &'static str {
    match code {
        RunErrorCode::Timeout => "timeout",
        RunErrorCode::AuthRequired => "auth_required",
        RunErrorCode::Unavailable => "unavailable",
        RunErrorCode::UnsupportedConfiguration => "unsupported_configuration",
        RunErrorCode::PolicyUnsupported => "policy_unsupported",
        RunErrorCode::Protocol => "protocol",
        RunErrorCode::ProviderFailed => "provider_failed",
        RunErrorCode::ReplyTooLarge => "reply_too_large",
        RunErrorCode::Cancelled => "cancelled",
    }
}

fn record(db: &mut Connection, n: &Notice, result: Result<(), RunFailure>) -> Res<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if matches!(n.kind.as_str(), "worker_blocked" | "worker_help_requested") {
        let state = match result {
            Ok(()) => "handled",
            Err(error) if error.dispatch == DispatchState::NotDispatched => "unavailable",
            Err(_) => "uncertain",
        };
        if tx.execute(
            "UPDATE worker_leader_notices SET state=? WHERE event_id=? AND state='dispatching'",
            params![state, n.event_id],
        )? != 1
        {
            return Err(Error::Stale);
        }
        tx.commit()?;
        return Ok(());
    }
    let (state, why) = match result {
        Ok(()) => ("handled", None),
        Err(f) => (
            match f.dispatch {
                DispatchState::NotDispatched => "not_dispatched",
                DispatchState::Dispatched => "uncertain",
            },
            Some(reason(f.code)),
        ),
    };
    if tx.execute(
        "UPDATE wi_delivery SET state=?,reason=? WHERE event_id=? AND state='dispatching'",
        params![state, why, n.event_id],
    )? != 1
    {
        return Err(Error::Stale);
    }
    if state == "handled" {
        if tx.execute(
            "INSERT INTO wi_handled SELECT event_id,tries FROM wi_delivery WHERE event_id=?",
            [&n.event_id],
        )? != 1
        {
            return Err(Error::Stale);
        }
        if n.kind == "diff_unavailable"
            && tx.execute(
                "DELETE FROM mission_diff_pending_wakes WHERE incident_id=?1
               AND EXISTS (SELECT 1 FROM mission_diff_incidents
                 WHERE incident_id=?1 AND mission_id=?2 AND build_id=?3 AND project_id=?4)",
                params![
                    n.source_id,
                    n.build.mission_id,
                    n.build.build_id,
                    n.project_id
                ],
            )? != 1
        {
            return Err(Error::Stale);
        }
    }
    tx.commit()?;
    Ok(())
}

impl Service {
    pub(super) async fn deliver(&self, n: Notice, stop: Stop) -> Res<()> {
        let result = if stopping(&stop) {
            Err(RunFailure {
                code: RunErrorCode::Cancelled,
                dispatch: DispatchState::NotDispatched,
            })
        } else {
            (self.leader)(n.clone(), stop).await
        };
        self.db(move |db| record(db, &n, result)).await
    }
}
