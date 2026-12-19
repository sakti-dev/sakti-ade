use rusqlite::{Connection, OptionalExtension};
use sakti_protocol::{AgentAvailability, AgentCatalog, AgentConfiguration, AgentSelection};
use uuid::Uuid;

use super::{Fault, Outcome};

pub(super) fn uuid(id: &mut str) -> Outcome<()> {
    let value = Uuid::try_parse(id).map_err(|_| Fault::Invalid)?;
    if id.len() != 36
        || value.get_version_num() != 4
        || value.get_variant() != uuid::Variant::RFC4122
    {
        return Err(Fault::Invalid);
    }
    id.make_ascii_lowercase();
    Ok(())
}

pub(super) fn agent_id(id: &str) -> Outcome<()> {
    let bytes = id.as_bytes();
    if !(1..=64).contains(&bytes.len())
        || !bytes[0].is_ascii_lowercase()
        || !bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
    {
        return Err(Fault::Invalid);
    }
    Ok(())
}

pub(super) fn configuration(
    db: &Connection,
    config: &AgentConfiguration,
    catalog: &AgentCatalog,
    execution: bool,
) -> Outcome<()> {
    agent_id(&config.agent_id)?;
    if config.model.as_ref().is_some_and(|m| m.len() > 256)
        || config
            .options
            .iter()
            .any(|(k, v)| k.len() > 64 || v.len() > 256)
    {
        return Err(Fault::TooLarge);
    }
    if config.options.len() > 32
        || config
            .options
            .iter()
            .any(|(k, v)| k.trim().is_empty() || v.trim().is_empty())
        || config.model.as_ref().is_some_and(|m| m.trim().is_empty())
    {
        return Err(Fault::Invalid);
    }
    let agent = catalog
        .agents
        .iter()
        .find(|a| a.agent_id == config.agent_id)
        .ok_or(Fault::Unknown)?;
    if agent.availability == AgentAvailability::Unsupported {
        return Err(Fault::Unsupported);
    }
    if config.model.as_ref().is_some_and(|model| {
        !agent.models.iter().any(|m| &m.model_id == model)
            && !super::model_preferences::is_custom(db, &config.agent_id, model)
    }) || config.options.iter().any(|(key, value)| {
        !agent
            .options
            .iter()
            .any(|o| &o.option_id == key && o.values.contains(value))
    }) {
        return Err(Fault::Unsupported);
    }
    if execution && agent.availability != AgentAvailability::Available {
        return Err(Fault::Unavailable);
    }
    Ok(())
}

pub(super) fn selection(
    db: &Connection,
    catalog: &AgentCatalog,
    selection: &AgentSelection,
    execution: bool,
) -> Outcome<()> {
    configuration(db, &selection.configuration, catalog, execution)?;
    if execution && !super::runtime_enabled(db, &selection.configuration.agent_id)? {
        return Err(Fault::Unavailable);
    }
    if let Some(id) = &selection.profile_id {
        let stored: Option<String> = db
            .query_row(
                "SELECT configuration FROM agents_profiles WHERE profile_id = ?",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        let stored = stored.ok_or(Fault::ProfileMismatch)?;
        let stored: AgentConfiguration = serde_json::from_str(&stored).map_err(|_| Fault::Store)?;
        if stored != selection.configuration {
            return Err(Fault::ProfileMismatch);
        }
    }
    Ok(())
}
