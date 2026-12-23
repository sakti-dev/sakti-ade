//! Model selection for read-only child runs using the same settings as Providers.
use super::{Discovery, Fault, model_preferences, read_only_policy, store, validation};
use crate::db;
use sakti_protocol::{AgentAvailability, AgentConfiguration, AgentSelection};
use serde_json::{Value, json};
use std::path::Path;

pub(crate) async fn list(root: &Path, args: Value) -> Result<Value, String> {
    let offset = match args.get("offset") {
        Some(value) => value
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or("invalid_offset")?,
        None => 0,
    };
    if !args
        .as_object()
        .is_some_and(|fields| fields.keys().all(|key| key == "offset"))
    {
        return Err("invalid_provider_list_arguments".into());
    }
    let mut db = db::connect_sqlite(&root.join("host.sqlite3"), db::Policy::Observation)
        .await
        .map_err(|_| "provider_catalog_unavailable")?;
    let catalog = Discovery(root.to_owned())
        .catalog()
        .await
        .map_err(|_| "provider_catalog_unavailable")?;
    let disabled = store::disabled_runtimes(&mut db)
        .await
        .map_err(|_| "provider_catalog_unavailable")?;
    let mut providers = Vec::new();
    let mut more = false;
    const PAGE_SIZE: usize = 16;
    for agent in catalog.agents {
        let id = agent.agent_id;
        if !read_only_policy(&id)
            || agent.availability != AgentAvailability::Available
            || disabled.contains(&id)
        {
            continue;
        }
        let prefs = model_preferences::get(&mut db, &id)
            .await
            .map_err(|_| "provider_catalog_unavailable")?;
        let mut models: Vec<_> = agent
            .models
            .into_iter()
            .map(|model| (model.model_id, model.name))
            .collect();
        for custom in &prefs.custom {
            if !models.iter().any(|(id, _)| id == custom) {
                models.push((custom.clone(), custom.clone()));
            }
        }
        models.retain(|(id, _)| !prefs.hidden.contains(id));
        more |= models.len().saturating_sub(offset) > PAGE_SIZE;
        let models: Vec<_> = models
            .into_iter()
            .skip(offset)
            .take(PAGE_SIZE)
            .map(|(id, name)| json!({"id":id,"name":name.chars().take(128).collect::<String>()}))
            .collect();
        providers.push(json!({"id":id,"name":agent.name,"models":models}));
    }
    Ok(json!({"providers":providers,"next_offset":more.then(|| offset + PAGE_SIZE)}))
}

pub(crate) async fn explicit(
    root: &Path,
    provider: String,
    model: String,
) -> Result<AgentSelection, String> {
    if !read_only_policy(&provider) {
        return Err("unsupported_subagent_provider".into());
    }
    let mut db = db::connect_sqlite(&root.join("host.sqlite3"), db::Policy::Observation)
        .await
        .map_err(|_| "provider_catalog_unavailable")?;
    if !super::plan_runtime_enabled(&mut db, &provider)
        .await
        .map_err(|_| "provider_catalog_unavailable")?
    {
        return Err("provider_disabled".into());
    }
    let catalog = Discovery(root.to_owned())
        .catalog()
        .await
        .map_err(|_| "provider_catalog_unavailable")?;
    if !catalog.agents.iter().any(|agent| {
        agent.agent_id == provider && agent.availability == AgentAvailability::Available
    }) {
        return Err("provider_unavailable".into());
    }
    let prefs = model_preferences::get(&mut db, &provider)
        .await
        .map_err(|_| "provider_catalog_unavailable")?;
    if prefs.hidden.contains(&model) {
        return Err("model_not_selectable".into());
    }
    let selection = AgentSelection {
        profile_id: None,
        configuration: AgentConfiguration {
            agent_id: provider,
            model: Some(model),
            options: Default::default(),
        },
    };
    validation::selection(&mut db, &catalog, &selection, true)
        .await
        .map_err(|fault| match fault {
            Fault::Unavailable => "provider_unavailable",
            Fault::Store => "provider_catalog_unavailable",
            _ => "model_not_selectable",
        })?;
    Ok(selection)
}
