use super::{Fault, Outcome, queries};
use reylo::sqlx::{Connection as _, SqliteConnection};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Preferences {
    revision: u32,
    pub(super) hidden: Vec<String>,
    favorites: Vec<String>,
    order: Vec<String>,
    pub(super) custom: Vec<String>,
}

fn decode(raw: Option<String>) -> Outcome<Preferences> {
    raw.map(|text| serde_json::from_str(&text).map_err(|_| Fault::Store))
        .transpose()
        .map(Option::unwrap_or_default)
}

pub(super) async fn get(db: &mut SqliteConnection, agent: &str) -> Outcome<Preferences> {
    let row = queries::get_agent_model_preferences::Query { agent_id: agent }
        .run(db)
        .await?;
    decode(row.map(|row| row.document))
}

pub(super) async fn save(
    db: &mut SqliteConnection,
    descriptor: &sakti_protocol::AgentDescriptor,
    mut next: Preferences,
) -> Outcome<Preferences> {
    let agent = descriptor.agent_id.as_str();
    for list in [&next.hidden, &next.favorites, &next.order, &next.custom] {
        if list.len() > 128
            || list.iter().any(|id| !valid_id(id))
            || list.iter().collect::<BTreeSet<_>>().len() != list.len()
        {
            return Err(Fault::Invalid);
        }
    }
    if !next.custom.is_empty() && !matches!(agent, "codex" | "pi" | "mistral-vibe") {
        return Err(Fault::Unsupported);
    }
    if agent == "pi"
        && next.custom.iter().any(|id| {
            !id.split_once('/').is_some_and(|(provider, model)| {
                [provider, model].iter().all(|part| {
                    !part.is_empty()
                        && !part.starts_with('-')
                        && part
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"-_./:".contains(&c))
                })
            })
        })
    {
        return Err(Fault::Invalid);
    }
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let previous = get(&mut tx, agent).await?;
    if previous.revision != next.revision {
        return Err(Fault::Stale);
    }
    if next.custom.iter().any(|id| {
        !previous.custom.contains(id) && descriptor.models.iter().any(|model| model.model_id == *id)
    }) {
        return Err(Fault::Invalid);
    }
    next.revision = next.revision.checked_add(1).ok_or(Fault::Exhausted)?;
    let raw = serde_json::to_string(&next).map_err(|_| Fault::Store)?;
    queries::save_agent_model_preferences::Query {
        agent_id: agent,
        document: &raw,
    }
    .run(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(next)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 256 && id.trim() == id && !id.chars().any(char::is_control)
}

pub(super) async fn is_custom_async(db: &mut SqliteConnection, agent: &str, model: &str) -> bool {
    matches!(agent, "codex" | "pi" | "mistral-vibe")
        && get(db, agent)
            .await
            .is_ok_and(|prefs| prefs.custom.iter().any(|id| id == model))
}

#[cfg_attr(
    test,
    allow(dead_code, reason = "Agents-only fixtures omit runtime adapters")
)]
pub(crate) async fn is_custom_at(root: &std::path::Path, agent: &str, model: Option<&str>) -> bool {
    let Some(model) = model else {
        return false;
    };
    let Ok(mut db) =
        crate::db::connect_sqlite(&root.join("host.sqlite3"), crate::db::Policy::Observation).await
    else {
        return false;
    };
    is_custom_async(&mut db, agent, model).await
}
