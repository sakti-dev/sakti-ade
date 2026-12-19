use super::{Fault, Outcome};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Preferences {
    revision: u32,
    hidden: Vec<String>,
    favorites: Vec<String>,
    order: Vec<String>,
    custom: Vec<String>,
}

pub(super) fn get(db: &Connection, agent: &str) -> Outcome<Preferences> {
    let raw: Option<String> = db
        .query_row(
            "SELECT document FROM agent_model_preferences WHERE agent_id=?",
            [agent],
            |row| row.get(0),
        )
        .optional()?;
    raw.map(|text| serde_json::from_str(&text).map_err(|_| Fault::Store))
        .transpose()
        .map(Option::unwrap_or_default)
}

pub(super) fn save(
    db: &mut Connection,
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
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let previous = get(&tx, agent)?;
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
    tx.execute(
        "INSERT INTO agent_model_preferences(agent_id,document) VALUES(?,?)
         ON CONFLICT(agent_id) DO UPDATE SET document=excluded.document",
        (agent, raw),
    )?;
    tx.commit()?;
    Ok(next)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 256 && id.trim() == id && !id.chars().any(char::is_control)
}

pub(crate) fn is_custom(db: &Connection, agent: &str, model: &str) -> bool {
    matches!(agent, "codex" | "pi" | "mistral-vibe")
        && get(db, agent).is_ok_and(|prefs| prefs.custom.iter().any(|id| id == model))
}

#[cfg_attr(
    test,
    allow(dead_code, reason = "Agents-only fixtures omit runtime adapters")
)]
pub(crate) fn is_custom_at(root: &std::path::Path, agent: &str, model: &str) -> bool {
    crate::db::open(root.join("host.sqlite3"), crate::db::Policy::Observation)
        .is_ok_and(|db| is_custom(&db, agent, model))
}
