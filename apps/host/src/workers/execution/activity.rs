use std::{
    path::{Component, Path},
    time::{SystemTime, UNIX_EPOCH},
};

use reylo::sqlx::{self, SqliteConnection};
use sakti_protocol::ToolKind;

#[rustfmt::skip]
#[allow(dead_code, unused_imports, reason = "Reylo generates additional query methods and the schema probe is fixture-only")]
#[allow(clippy::clone_on_copy, reason = "Reylo 0.13 clones borrowed query parameters")]
#[path = "activity_queries.rs"]
mod queries;

#[derive(Debug)]
pub(crate) enum Event {
    Start {
        ordinal: u32,
        kind: ToolKind,
        path: Option<String>,
    },
    End {
        ordinal: u32,
        failed: bool,
    },
}

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|time| u64::try_from(time.as_millis()).ok())
        .unwrap_or(0)
}

/// Only emit an ordinary repository-relative path. Tool arguments and raw
/// provider results are never part of this projection.
pub(crate) fn relative_path(value: &str, root: &Path) -> Option<String> {
    let path = Path::new(value);
    let path = if path.is_absolute() {
        path.strip_prefix(root).ok()?
    } else {
        path
    };
    let mut parts = Vec::new();
    for part in path.components() {
        match part {
            Component::CurDir => (),
            Component::Normal(name) => {
                let name = name.to_str()?;
                if name.eq_ignore_ascii_case(".git")
                    || name.chars().any(|c| c.is_control() || c == '\\')
                {
                    return None;
                }
                parts.push(name);
            }
            _ => return None,
        }
    }
    let relative = parts.join("/");
    (!relative.trim().is_empty() && relative.len() <= 256).then_some(relative)
}

pub(super) async fn record(
    db: &mut SqliteConnection,
    operation_id: &str,
    started: u64,
    event: Event,
) -> sqlx::Result<()> {
    #[cfg(test)]
    if !queries::activity_installed::Query
        .run(&mut *db)
        .await?
        .installed
    {
        return Ok(());
    }
    match event {
        Event::Start {
            ordinal,
            kind,
            path,
        } => {
            let started_ms =
                i64::try_from(started).map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
            queries::start_activity_run::Query {
                operation_id,
                started_ms,
            }
            .run(&mut *db)
            .await?;
            queries::start_activity_tool::Query {
                operation_id,
                ordinal: i64::from(ordinal),
                kind: kind.as_str(),
                path: path.as_deref(),
            }
            .run(db)
            .await?;
        }
        Event::End { ordinal, failed } => {
            queries::finish_activity_tool::Query {
                operation_id,
                ordinal: i64::from(ordinal),
                status: if failed { "failed" } else { "completed" },
            }
            .run(db)
            .await?;
        }
    }
    Ok(())
}

pub(super) async fn finish(db: &mut SqliteConnection, operation: &str) -> sqlx::Result<()> {
    if queries::activity_installed::Query
        .run(&mut *db)
        .await?
        .installed
    {
        let ended = i64::try_from(now()).map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
        sqlx::query(
            "UPDATE worker_activity_runs SET ended_ms=max(started_ms,?2)
             WHERE operation_id=?1 AND ended_ms IS NULL",
        )
        .bind(operation)
        .bind(ended)
        .execute(db)
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Event, record, relative_path};
    use reylo::sqlx::{self, Connection as _, SqliteConnection};
    use sakti_protocol::ToolKind;
    use std::path::Path;

    #[test]
    fn paths_reveal_only_bounded_repository_relative_names() {
        let root = Path::new("/work/project");
        assert_eq!(
            relative_path("/work/project/src/main.rs", root).as_deref(),
            Some("src/main.rs")
        );
        for private in [
            "/work/project-other/token",
            "../token",
            ".git/config",
            "x\\token",
            "x\ntoken",
            " ",
        ] {
            assert_eq!(relative_path(private, root), None, "{private:?}");
        }
    }

    #[tokio::test]
    async fn activity_requires_a_dispatched_operation_that_has_not_been_reaped() {
        let fixture = tempfile::tempdir().unwrap();
        let database = fixture.path().join("worker.sqlite3");
        let mut db = SqliteConnection::connect_with(
            &sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&database)
                .create_if_missing(true),
        )
        .await
        .unwrap();
        sqlx::raw_sql(concat!(
            "CREATE TABLE worker_runs(operation_id TEXT PRIMARY KEY, dispatch TEXT NOT NULL, reaped INTEGER NOT NULL);",
            include_str!("../../../tests/fixtures/schema/worker-activity.sql"),
            "INSERT INTO worker_runs VALUES ('op', 'queued', 0);",
        )).execute(&mut db).await.unwrap();
        let start = |ordinal| Event::Start {
            ordinal,
            kind: ToolKind::Read,
            path: Some("src/main.rs".into()),
        };
        let write = |event| {
            crate::db::write_sqlite(&database, crate::db::Policy::Worker, async move |db| {
                record(db, "op", 10, event).await
            })
        };
        write(start(1)).await.unwrap();
        sqlx::query("UPDATE worker_runs SET dispatch = 'dispatched'")
            .execute(&mut db)
            .await
            .unwrap();
        write(start(2)).await.unwrap();
        write(Event::End {
            ordinal: 2,
            failed: false,
        })
        .await
        .unwrap();
        sqlx::query("UPDATE worker_runs SET reaped = 1")
            .execute(&mut db)
            .await
            .unwrap();
        write(start(3)).await.unwrap();
        let rows: Vec<(i64, String)> =
            sqlx::query_as("SELECT ordinal, status FROM worker_activity_tools ORDER BY ordinal")
                .fetch_all(&mut db)
                .await
                .unwrap();
        assert_eq!(rows, vec![(2, "completed".into())]);
    }
}
