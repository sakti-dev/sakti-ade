use reylo::sqlx::SqliteConnection;
use sakti_protocol::{
    AgentAvailability, AgentCatalog, AgentConfiguration, AgentDescriptor, AgentSelection,
};
use uuid::Uuid;

use super::{Fault, Outcome, model_preferences, queries, store};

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

fn configuration_agent<'a>(
    config: &AgentConfiguration,
    catalog: &'a AgentCatalog,
) -> Outcome<&'a AgentDescriptor> {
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
    Ok(agent)
}

fn unadvertised_model<'a>(
    config: &'a AgentConfiguration,
    agent: &AgentDescriptor,
) -> Option<&'a str> {
    config
        .model
        .as_deref()
        .filter(|model| !agent.models.iter().any(|known| known.model_id == *model))
}

fn configuration_options(
    config: &AgentConfiguration,
    agent: &AgentDescriptor,
    execution: bool,
) -> Outcome<()> {
    if config.options.iter().any(|(key, value)| {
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

pub(super) async fn configuration(
    db: &mut SqliteConnection,
    config: &AgentConfiguration,
    catalog: &AgentCatalog,
    execution: bool,
) -> Outcome<()> {
    let agent = configuration_agent(config, catalog)?;
    if let Some(model) = unadvertised_model(config, agent)
        && !model_preferences::is_custom_async(db, &config.agent_id, model).await
    {
        return Err(Fault::Unsupported);
    }
    configuration_options(config, agent, execution)
}

fn matching_profile(stored: Option<String>, config: &AgentConfiguration) -> Outcome<()> {
    let stored = stored.ok_or(Fault::ProfileMismatch)?;
    let stored: AgentConfiguration = serde_json::from_str(&stored).map_err(|_| Fault::Store)?;
    if stored != *config {
        return Err(Fault::ProfileMismatch);
    }
    Ok(())
}

pub(super) async fn selection(
    db: &mut SqliteConnection,
    catalog: &AgentCatalog,
    selection: &AgentSelection,
    execution: bool,
) -> Outcome<()> {
    let config = &selection.configuration;
    configuration(db, config, catalog, execution).await?;
    if execution
        && store::disabled_runtimes(db)
            .await?
            .contains(&config.agent_id)
    {
        return Err(Fault::Unavailable);
    }
    if let Some(id) = &selection.profile_id {
        let stored = queries::get_agent_profile_configuration::Query { profile_id: id }
            .run(db)
            .await?
            .map(|row| row.configuration);
        matching_profile(stored, config)?;
    }
    Ok(())
}
