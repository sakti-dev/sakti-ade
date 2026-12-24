//! The provider dispatch boundary is the committed "dispatching" transition.
//! A successful handling receipt and consuming the diff outbox are inseparable.
use super::{
    Error, Res, Service, Stop, stopping,
    store::{self, Build},
    valid,
};
use crate::lifecycle_contract::BuildKey;
use reylo::sqlx::{self, SqliteConnection};
use sakti_protocol::AgentSelection;
use sakti_runtime_contract::{DispatchState, RunErrorCode, RunFailure};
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

pub(super) async fn enqueue(
    db: &mut SqliteConnection,
    build: &Build,
    project: &str,
    kind: &str,
    source: &str,
) -> Res<()> {
    let event = Uuid::new_v4().to_string();
    let selection = serde_json::to_string(&build.selection).map_err(|_| Error::Storage)?;
    sqlx::query(
        "INSERT INTO lifecycle_leader_events(event_id,build_id,project_id,kind,source_id)
         VALUES(?,?,?,?,?)",
    )
    .bind(&event)
    .bind(&build.key.build_id)
    .bind(project)
    .bind(kind)
    .bind(source)
    .execute(&mut *db)
    .await?;
    sqlx::query(
        "INSERT INTO wi_delivery(event_id,mission_id,revision,selection_json,state)
         VALUES(?,?,?,?,'queued')",
    )
    .bind(event)
    .bind(&build.key.mission_id)
    .bind(build.key.spec_revision)
    .bind(selection)
    .execute(db)
    .await?;
    Ok(())
}

async fn ingest(db: &mut SqliteConnection) -> Res<()> {
    // A recovered incident remains a fact. Never relabel it to fit a new Build.
    let rows = sqlx::query_as::<_, (String, String, String, String)>("SELECT i.incident_id,i.mission_id,i.project_id,i.build_id FROM mission_diff_pending_wakes w
         JOIN mission_diff_incidents i USING(incident_id)
         JOIN mission_delivery_gate g USING(mission_id,build_id)
         JOIN build_authorizations b USING(mission_id,build_id)
         JOIN build_members m USING(build_id,project_id)
         WHERE b.state='ready' AND m.state='ready' AND g.approved_revision=b.revision
           AND g.spec_revision=b.revision AND NOT EXISTS (
             SELECT 1 FROM lifecycle_leader_events e
             WHERE e.kind='diff_unavailable' AND e.source_id=i.incident_id)
         ORDER BY w.sequence LIMIT 16")
        .fetch_all(&mut *db).await?;
    for (source, mission, project, bid) in rows {
        let Some(build) = store::audit(db, &bid).await? else {
            continue;
        };
        if !valid(&source)
            || build.key.mission_id != mission
            || !build.members.iter().any(|member| member.id == project)
        {
            continue;
        }
        store::seed(db, &bid).await?;
        enqueue(db, &build, &project, "diff_unavailable", &source).await?;
    }
    Ok(())
}

type NoticeRow = (String, String, String, u32, String, String, String, String);

pub(super) async fn claim(db: &mut SqliteConnection) -> Res<Option<Notice>> {
    ingest(db).await?;
    let next: Option<NoticeRow> = sqlx::query_as(
        "SELECT e.event_id,e.build_id,d.mission_id,d.revision,e.project_id,e.kind,
                e.source_id,d.selection_json FROM wi_delivery d
           JOIN lifecycle_leader_events e USING(event_id)
           JOIN lifecycle_state s USING(build_id)
           JOIN mission_delivery_gate g USING(mission_id,build_id)
          WHERE s.resume_required=0 AND d.state IN ('queued','not_dispatched')
            AND d.tries<2 AND g.spec_revision=d.revision AND g.approved_revision=d.revision
          ORDER BY d.seq LIMIT 1",
    )
    .fetch_optional(&mut *db)
    .await?;
    let Some((event_id, build_id, mission_id, spec_revision, project_id, kind, source_id, raw)) =
        next
    else {
        return claim_worker(db).await;
    };
    let build = BuildKey {
        build_id,
        mission_id,
        spec_revision,
    };
    let selection = serde_json::from_str(&raw).map_err(|_| Error::Storage)?;
    let current = store::audit(db, &build.build_id)
        .await?
        .ok_or(Error::Stale)?;
    if !valid(&event_id)
        || !valid(&source_id)
        || current.key != build
        || selection != current.selection
        || !current.members.iter().any(|member| member.id == project_id)
    {
        return Err(Error::Stale);
    }
    let claimed = sqlx::query(
        "UPDATE wi_delivery SET state='dispatching',tries=tries+1,prior_failure=reason,reason=NULL
         WHERE event_id=? AND state IN ('queued','not_dispatched') AND tries<2",
    )
    .bind(&event_id)
    .execute(db)
    .await?;
    if claimed.rows_affected() != 1 {
        return Err(Error::Stale);
    }
    Ok(Some(Notice {
        event_id,
        build,
        project_id,
        kind,
        source_id,
        selection,
    }))
}

async fn claim_worker(db: &mut SqliteConnection) -> Res<Option<Notice>> {
    if !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='worker_leader_notices' AND type='table')",
    ).fetch_one(&mut *db).await? {
        return Ok(None);
    }
    let next = sqlx::query_as::<_, (String, String, String, String, String)>(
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
    )
    .fetch_optional(&mut *db)
    .await?;
    let Some((event_id, build_id, project_id, kind, source_id)) = next else {
        return Ok(None);
    };
    let build = store::audit(db, &build_id).await?;
    let authorized = build
        .as_ref()
        .is_some_and(|b| b.members.iter().any(|m| m.id == project_id))
        && valid(&source_id)
        && valid(&event_id);
    let claimed =
        sqlx::query("UPDATE worker_leader_notices SET state=? WHERE event_id=? AND state='queued'")
            .bind(if authorized {
                "dispatching"
            } else {
                "unavailable"
            })
            .bind(&event_id)
            .execute(db)
            .await?;
    if claimed.rows_affected() != 1 {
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
        RunErrorCode::SubscriptionInactive => "provider_failed",
        RunErrorCode::Unavailable | RunErrorCode::StartupBusy => "unavailable",
        RunErrorCode::IndexUnavailable => "index_unavailable",
        RunErrorCode::UnsupportedConfiguration => "unsupported_configuration",
        RunErrorCode::PolicyUnsupported => "policy_unsupported",
        RunErrorCode::Protocol => "protocol",
        RunErrorCode::ProviderFailed => "provider_failed",
        RunErrorCode::ReplyTooLarge => "reply_too_large",
        RunErrorCode::Cancelled => "cancelled",
    }
}

async fn record(db: &mut SqliteConnection, n: &Notice, result: Result<(), RunFailure>) -> Res<()> {
    if matches!(n.kind.as_str(), "worker_blocked" | "worker_help_requested") {
        let state = match result {
            Ok(()) => "handled",
            Err(error) if error.dispatch == DispatchState::NotDispatched => "unavailable",
            Err(_) => "uncertain",
        };
        let change = sqlx::query(
            "UPDATE worker_leader_notices SET state=? WHERE event_id=? AND state='dispatching'",
        )
        .bind(state)
        .bind(&n.event_id)
        .execute(db)
        .await?;
        if change.rows_affected() != 1 {
            return Err(Error::Stale);
        }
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
    let change = sqlx::query(
        "UPDATE wi_delivery SET state=?,reason=? WHERE event_id=? AND state='dispatching'",
    )
    .bind(state)
    .bind(why)
    .bind(&n.event_id)
    .execute(&mut *db)
    .await?;
    if change.rows_affected() != 1 {
        return Err(Error::Stale);
    }
    if state == "handled" {
        let receipt = sqlx::query(
            "INSERT INTO wi_handled SELECT event_id,tries FROM wi_delivery WHERE event_id=?",
        )
        .bind(&n.event_id)
        .execute(&mut *db)
        .await?;
        if receipt.rows_affected() != 1 {
            return Err(Error::Stale);
        }
        if n.kind == "diff_unavailable"
            && sqlx::query(
                "DELETE FROM mission_diff_pending_wakes WHERE incident_id=?1
               AND EXISTS (SELECT 1 FROM mission_diff_incidents
                 WHERE incident_id=?1 AND mission_id=?2 AND build_id=?3 AND project_id=?4)",
            )
            .bind(&n.source_id)
            .bind(&n.build.mission_id)
            .bind(&n.build.build_id)
            .bind(&n.project_id)
            .execute(db)
            .await?
            .rows_affected()
                != 1
        {
            return Err(Error::Stale);
        }
    }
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
        self.write(move |db| Box::pin(async move { record(db, &n, result).await }))
            .await
    }
}
