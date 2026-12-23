use super::{Builds, DB, Error, Res};
#[cfg(test)]
use crate::builds::db;
#[cfg(not(test))]
use crate::db;
use reylo::sqlx::{self, Connection as _, SqliteConnection};
use sakti_protocol::{
    BuildPreparation, BuildPreparationError as E, BuildWorktree, WorktreePreparationStatus as S,
};
use serde::{Serialize, de::DeserializeOwned};
use std::path::Path;

pub(super) async fn connect_sqlx(data: &Path) -> Res<SqliteConnection> {
    Ok(db::connect_sqlite(&data.join("host.sqlite3"), db::Policy::Delivery).await?)
}

pub(super) fn encode<T: Serialize>(x: &T) -> Res<String> {
    serde_json::to_string(x).map_err(|_| DB)
}
fn value<T: DeserializeOwned>(s: &str) -> Res<T> {
    serde_json::from_value(serde_json::Value::String(s.into())).map_err(|_| DB)
}
fn tag<T: Serialize>(x: T) -> Res<String> {
    serde_json::to_value(x)
        .map_err(|_| DB)?
        .as_str()
        .map(str::to_owned)
        .ok_or(DB)
}
pub(super) type Gate = (u32, Option<u32>, Option<String>);
pub(super) async fn gate(c: &mut SqliteConnection, mid: &str) -> Res<Option<Gate>> {
    Ok(sqlx::query_as("SELECT spec_revision,approved_revision,build_id FROM mission_delivery_gate WHERE mission_id=?")
        .bind(mid)
        .fetch_optional(c)
        .await?)
}

const BUILD_ROW: &str =
    "SELECT build_id,revision,state,error FROM build_authorizations WHERE mission_id=?";
const MEMBERS: &str = "SELECT project_id,base_branch,base_commit,branch,path,state,error FROM build_members WHERE build_id=? ORDER BY project_id";

type BuildRow = (String, u32, String, Option<String>);
type MemberRow = (
    String,
    String,
    String,
    String,
    Option<String>,
    String,
    Option<String>,
);

pub(super) async fn current(c: &mut SqliteConnection, mid: &str) -> Res<Option<BuildPreparation>> {
    let row: Option<BuildRow> = sqlx::query_as(BUILD_ROW)
        .bind(mid)
        .fetch_optional(&mut *c)
        .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let members = sqlx::query_as(MEMBERS).bind(&row.0).fetch_all(c).await?;
    preparation(mid, row, members).map(Some)
}

fn preparation(mid: &str, row: BuildRow, members: Vec<MemberRow>) -> Res<BuildPreparation> {
    let (build_id, specification_revision, state, error) = row;
    let projects = members
        .into_iter()
        .map(
            |(project_id, base_branch, base_commit, branch, path, state, error)| {
                Ok(BuildWorktree {
                    project_id,
                    base_branch,
                    base_commit,
                    branch,
                    path,
                    status: value(&state)?,
                    error_code: error.as_deref().map(value).transpose()?,
                })
            },
        )
        .collect::<Res<Vec<_>>>()?;
    Ok(BuildPreparation {
        build_id,
        mission_id: mid.into(),
        specification_revision,
        status: value(&state)?,
        error_code: error.as_deref().map(value).transpose()?,
        projects,
    })
}
pub(super) async fn replay(
    c: &mut SqliteConnection,
    mid: &str,
    request: &str,
    kind: &str,
    payload: &str,
) -> Res<Option<BuildPreparation>> {
    let identity: Option<(String, String, String)> = sqlx::query_as(
        "SELECT b.mission_id,o.kind,o.payload FROM build_operations o JOIN build_authorizations b USING(build_id) WHERE request_id=?",
    ).bind(request).fetch_optional(&mut *c).await?;
    match identity {
        Some((m, k, p)) if m == mid && k == kind && p == payload => current(c, mid).await,
        Some(_) => Err(Error::Code("request_id_conflict")),
        None => Ok(None),
    }
}

impl Builds {
    pub(super) async fn write<T: Send + 'static>(
        &self,
        f: impl for<'a> FnOnce(&'a mut SqliteConnection) -> super::WriteFuture<'a, T> + Send + 'static,
    ) -> Res<T> {
        let file = self.data.join("host.sqlite3");
        tokio::spawn(async move {
            let mut db = db::connect_sqlite(&file, db::Policy::Delivery).await?;
            let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
            let result = f(&mut tx).await?;
            tx.commit().await?;
            Ok(result)
        })
        .await
        .map_err(|_| DB)?
    }
}

pub(super) async fn mark(s: &Builds, bid: &str, pid: &str, state: S, err: Option<E>) -> Res<()> {
    let st = tag(state)?;
    let error = err.map(tag).transpose()?;
    let mut db = db::connect_sqlite(&s.data.join("host.sqlite3"), db::Policy::Delivery).await?;
    let changed =
        sqlx::query("UPDATE build_members SET state=?,error=? WHERE build_id=? AND project_id=?")
            .bind(st)
            .bind(error)
            .bind(bid)
            .bind(pid)
            .execute(&mut db)
            .await?
            .rows_affected();
    if changed != 1 {
        return Err(DB);
    }
    Ok(())
}

pub(super) async fn aggregate(s: &Builds, mid: &str, stopped: bool) -> Res<()> {
    let file = s.data.join("host.sqlite3");
    let mid = mid.to_owned();
    let reserve = s.graph_reservation.get().copied();
    tokio::spawn(async move {
        let mut db = db::connect_sqlite(&file, db::Policy::Delivery).await?;
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
        let b = current(&mut tx, &mid).await?.ok_or(DB)?;
        let err = b.projects.iter().find_map(|p| p.error_code);
        let (state, error) = if stopped {
            ("interrupted", Some("host_interrupted".into()))
        } else if let Some(e) = err {
            ("failed", Some(tag(e)?))
        } else if b.projects.iter().all(|p| p.status == S::Ready) {
            ("ready", None)
        } else {
            return Err(DB);
        };
        sqlx::query("UPDATE build_authorizations SET state=?,error=? WHERE build_id=?")
            .bind(state)
            .bind(&error)
            .bind(&b.build_id)
            .execute(&mut *tx)
            .await?;
        if state == "ready"
            && let Some(reserve) = reserve
        {
            reserve(&mut tx, &mid, &b.build_id).await?;
        }
        tx.commit().await?;
        if let Some(code) = error {
            tracing::warn!(event = "build_preparation_finished", mission_id = %mid,
                build_id = %b.build_id, state, code);
        } else {
            tracing::info!(event = "build_preparation_finished", mission_id = %mid,
                build_id = %b.build_id, state);
        }
        Ok(())
    })
    .await
    .map_err(|_| DB)?
}
const RESET_BUILD: &str = "UPDATE build_authorizations SET state='preparing',error=NULL
     WHERE build_id=? AND state IN ('failed','interrupted')";
const RETRY_OPERATION: &str = "INSERT INTO build_operations VALUES(?,?,'retry',?)";

pub(super) async fn stage_retry_sqlx(
    c: &mut SqliteConnection,
    op: &sakti_protocol::RetryBuildPreparation,
    payload: &str,
) -> Res<()> {
    if sqlx::query(RESET_BUILD)
        .bind(&op.expected_build_id)
        .execute(&mut *c)
        .await?
        .rows_affected()
        != 1
    {
        return Err(DB);
    }
    sqlx::query(RETRY_OPERATION)
        .bind(&op.request_id)
        .bind(&op.expected_build_id)
        .bind(payload)
        .execute(c)
        .await?;
    Ok(())
}
