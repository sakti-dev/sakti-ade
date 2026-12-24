use reylo::sqlx::{self, SqliteConnection};
use sakti_protocol::{OrchestrationTodo, SliceHandoff};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Pending,
    InProgress,
    Done,
    Skipped,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Item {
    id: String,
    text: String,
    required: bool,
    status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

impl From<OrchestrationTodo> for Item {
    fn from(seed: OrchestrationTodo) -> Self {
        Self {
            id: seed.id,
            text: seed.text,
            required: seed.required,
            status: Status::Pending,
            reason: None,
        }
    }
}

pub(crate) fn validate_update(current: &[Item], next: &[Item]) -> Result<(), &'static str> {
    let mut ids = BTreeSet::new();
    if next.len() > 32
        || next.iter().any(|item| {
            item.id.trim().is_empty()
                || item.id.len() > 64
                || !ids.insert(&item.id)
                || item.text.trim().is_empty()
                || item.text.len() > 256
                || item
                    .reason
                    .as_ref()
                    .is_some_and(|reason| reason.trim().is_empty() || reason.len() > 1024)
                || (item.status == Status::Skipped && item.reason.is_none())
        })
    {
        return Err("invalid_todo_items");
    }
    if current.iter().filter(|item| item.required).any(|required| {
        !next
            .iter()
            .any(|item| item.id == required.id && item.text == required.text && item.required)
    }) {
        return Err("required_todo_cannot_be_removed");
    }
    Ok(())
}

pub(crate) fn can_complete(items: &[Item]) -> bool {
    items
        .iter()
        .all(|item| !item.required || matches!(item.status, Status::Done | Status::Skipped))
}

pub(crate) fn checks_passed(required: &[String], results: &serde_json::Value) -> bool {
    let Some(results) = results.as_array() else {
        return false;
    };
    let mut missing: BTreeSet<_> = required.iter().map(String::as_str).collect();
    results.len() == missing.len()
        && results.iter().all(|result| {
            result.as_object().is_some_and(|result| {
                result.len() == 3
                    && result.get("passed").and_then(serde_json::Value::as_bool) == Some(true)
                    && result
                        .get("evidence")
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|text| !text.trim().is_empty() && text.len() <= 2048)
                    && result
                        .get("check")
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|check| missing.remove(check))
            })
        })
}

pub(crate) async fn launch_handoff(
    db: &mut SqliteConnection,
    build: &str,
    step: &str,
) -> sqlx::Result<Option<SliceHandoff>> {
    // Standalone Worker adapter tests may use a schema without orchestration.
    if cfg!(test)
        && !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='orchestration_handoffs')",
        )
        .fetch_one(&mut *db)
        .await?
    {
        return Ok(None);
    }
    let payload: Option<String> = sqlx::query_scalar(
        "SELECT payload FROM orchestration_handoffs WHERE build_id=? AND step_id=?",
    )
    .bind(build)
    .bind(step)
    .fetch_optional(db)
    .await?;
    payload
        .map(|value| serde_json::from_str(&value).map_err(invalid_json))
        .transpose()
}

pub(crate) async fn read(
    db: &mut SqliteConnection,
    build: &str,
    step: &str,
) -> sqlx::Result<Option<Vec<Item>>> {
    let Some(handoff) = launch_handoff(db, build, step).await? else {
        return Ok(None);
    };
    let items: Option<String> =
        sqlx::query_scalar("SELECT items FROM orchestration_todos WHERE build_id=? AND step_id=?")
            .bind(build)
            .bind(step)
            .fetch_optional(db)
            .await?;
    match items {
        Some(text) => serde_json::from_str(&text).map(Some).map_err(invalid_json),
        None => Ok(Some(handoff.todos.into_iter().map(Item::from).collect())),
    }
}

pub(crate) async fn save(
    db: &mut SqliteConnection,
    build: &str,
    step: &str,
    items: &[Item],
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO orchestration_todos(build_id,step_id,items) VALUES(?,?,?)
         ON CONFLICT(build_id,step_id) DO UPDATE SET items=excluded.items",
    )
    .bind(build)
    .bind(step)
    .bind(serde_json::to_string(items).map_err(invalid_json)?)
    .execute(db)
    .await?;
    Ok(())
}

pub(crate) async fn project(
    db: &mut SqliteConnection,
    build: &str,
) -> sqlx::Result<BTreeMap<String, Vec<Item>>> {
    if cfg!(test)
        && !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='orchestration_handoffs')",
        )
        .fetch_one(&mut *db)
        .await?
    {
        return Ok(BTreeMap::new());
    }
    let rows: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT h.step_id,h.payload,t.items FROM orchestration_handoffs h
         LEFT JOIN orchestration_todos t USING(build_id,step_id) WHERE h.build_id=?",
    )
    .bind(build)
    .fetch_all(db)
    .await?;
    rows.into_iter()
        .map(|(step, payload, items)| {
            let items = match items {
                Some(items) => serde_json::from_str(&items).map_err(invalid_json)?,
                None => serde_json::from_str::<SliceHandoff>(&payload)
                    .map_err(invalid_json)?
                    .todos
                    .into_iter()
                    .map(Item::from)
                    .collect(),
            };
            Ok((step, items))
        })
        .collect()
}

fn invalid_json(error: serde_json::Error) -> sqlx::Error {
    sqlx::Error::Protocol(format!("Invalid orchestration todo: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_required_todos_and_accepts_only_explained_skips() {
        let initial = vec![Item::from(OrchestrationTodo {
            id: "check".into(),
            text: "Run CSV integration tests".into(),
            required: true,
        })];
        assert!(!can_complete(&initial));
        assert_eq!(
            validate_update(&initial, &[]),
            Err("required_todo_cannot_be_removed")
        );
        let mut attempt =
            serde_json::from_value::<Vec<Item>>(serde_json::to_value(&initial).unwrap()).unwrap();
        attempt[0].status = Status::Skipped;
        assert_eq!(
            validate_update(&initial, &attempt),
            Err("invalid_todo_items")
        );
        attempt[0].reason = Some("Existing integration test covers it and passed".into());
        assert_eq!(validate_update(&initial, &attempt), Ok(()));
        assert!(can_complete(&attempt));
    }
}
