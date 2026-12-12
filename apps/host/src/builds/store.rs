use super::{Builds, DB, Error, Res};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use sakti_protocol::{
    BuildPreparation, BuildPreparationError as E, BuildWorktree, WorktreePreparationStatus as S,
};
use serde::{Serialize, de::DeserializeOwned};
use std::{path::Path, time::Duration};

pub(super) fn connect(data: &Path) -> Res<Connection> {
    let c =
        Connection::open_with_flags(data.join("host.sqlite3"), OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    c.busy_timeout(Duration::from_secs(3))?;
    c.pragma_update(None, "foreign_keys", true)?;
    Ok(c)
}
impl Builds {
    pub(super) async fn db<T, F>(&self, f: F) -> Res<T>
    where
        F: FnOnce(&mut Connection) -> Res<T> + Send + 'static,
        T: Send + 'static,
    {
        let p = self.data.clone();
        tokio::task::spawn_blocking(move || f(&mut connect(&p)?))
            .await
            .map_err(|_| DB)?
    }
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
pub(super) fn gate(c: &Connection, mid: &str) -> Res<Option<Gate>> {
    Ok(c.query_row("SELECT spec_revision,approved_revision,build_id FROM mission_delivery_gate WHERE mission_id=?", [mid], |r|Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?)
}
pub(super) fn current(c: &Connection, mid: &str) -> Res<Option<BuildPreparation>> {
    let row = c
        .query_row(
            "SELECT build_id,revision,state,error FROM build_authorizations WHERE mission_id=?",
            [mid],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, u32>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            },
        )
        .optional()?;
    let Some((bid, revision, state, error)) = row else {
        return Ok(None);
    };
    let mut q = c.prepare("SELECT project_id,base_branch,base_commit,branch,path,state,error FROM build_members WHERE build_id=? ORDER BY project_id")?;
    let mut rows = q.query([&bid])?;
    let mut projects = Vec::new();
    while let Some(r) = rows.next()? {
        projects.push(BuildWorktree {
            project_id: r.get(0)?,
            base_branch: r.get(1)?,
            base_commit: r.get(2)?,
            branch: r.get(3)?,
            path: r.get(4)?,
            status: value(&r.get::<_, String>(5)?)?,
            error_code: r
                .get::<_, Option<String>>(6)?
                .as_deref()
                .map(value)
                .transpose()?,
        });
    }
    Ok(Some(BuildPreparation {
        build_id: bid,
        mission_id: mid.into(),
        specification_revision: revision,
        status: value(&state)?,
        error_code: error.as_deref().map(value).transpose()?,
        projects,
    }))
}
pub(super) fn replay(
    c: &Connection,
    mid: &str,
    request: &str,
    kind: &str,
    payload: &str,
) -> Res<Option<BuildPreparation>> {
    let identity = c.query_row("SELECT b.mission_id,o.kind,o.payload FROM build_operations o JOIN build_authorizations b USING(build_id) WHERE request_id=?", [request], |r|Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))).optional()?;
    match identity {
        Some((m, k, p)) if m == mid && k == kind && p == payload => current(c, mid),
        Some(_) => Err(Error::Code("request_id_conflict")),
        None => Ok(None),
    }
}
pub(super) async fn mark(s: &Builds, bid: &str, pid: &str, state: S, err: Option<E>) -> Res<()> {
    let (b, p) = (bid.to_owned(), pid.to_owned());
    let st = tag(state)?;
    let e = err.map(tag).transpose()?;
    s.db(move |c| {
        if c.execute(
            "UPDATE build_members SET state=?,error=? WHERE build_id=? AND project_id=?",
            params![st, e, b, p],
        )? != 1
        {
            return Err(DB);
        }
        Ok(())
    })
    .await
}
pub(super) async fn aggregate(s: &Builds, mid: &str, stopped: bool) -> Res<()> {
    let mid = mid.to_owned();
    s.db(move |c| {
        let t = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let b = current(&t, &mid)?.ok_or(DB)?;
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
        t.execute(
            "UPDATE build_authorizations SET state=?,error=? WHERE build_id=?",
            params![state, error, b.build_id],
        )?;
        t.commit()?;
        Ok(())
    })
    .await
}
