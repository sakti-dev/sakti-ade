use reylo::sqlx::{Connection as _, Executor as _, SqlStr, SqliteConnection};
use sakti_protocol::{
    AgentAvailability, AgentCatalog, AgentDescriptor, AgentPreference, AgentPreferences,
    AgentProfile, AgentProfiles, AgentRoleCapabilities, AgentRoleCapability, AgentRoleReadiness,
    AgentSelection, CreateAgentProfile, RecordAgentSelection, UpdateAgentPreferences,
};
use serde::Serialize;
use uuid::Uuid;

use super::{Discovery, Fault, Outcome, queries, read_only_policy, validation};

fn encode(value: &impl Serialize) -> Outcome<String> {
    serde_json::to_string(value).map_err(|_| Fault::Store)
}

fn decode_selection(raw: Option<String>) -> Outcome<Option<AgentSelection>> {
    raw.as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(|_| Fault::Store)
}

fn profile(profile_id: String, name: String, configuration: &str) -> Outcome<AgentProfile> {
    Ok(AgentProfile {
        profile_id,
        name,
        selection: serde_json::from_str(configuration).map_err(|_| Fault::Store)?,
    })
}

pub(super) async fn check(db: &mut SqliteConnection) -> Outcome<()> {
    revision(db).await?;
    for sql in [
        queries::list_agent_profiles::SQL,
        queries::list_agent_rankings::SQL,
        queries::get_agent_operation::SQL,
    ] {
        db.prepare(SqlStr::from_static(sql)).await?;
    }
    Ok(())
}

pub(super) async fn profiles(db: &mut SqliteConnection) -> Outcome<AgentProfiles> {
    let profiles = queries::list_agent_profiles::Query
        .run(db)
        .await?
        .into_iter()
        .map(|row| profile(row.profile_id, row.name, &row.configuration))
        .collect::<Outcome<_>>()?;
    Ok(AgentProfiles { profiles })
}

async fn table_exists(db: &mut SqliteConnection, name: &str) -> Outcome<bool> {
    Ok(queries::agents_table_exists::Query { name }
        .run(db)
        .await?
        .installed)
}

pub(super) async fn disabled_runtimes(db: &mut SqliteConnection) -> Outcome<Vec<String>> {
    // Standalone service fixtures can precede the enablement table.
    if !table_exists(db, "agents_disabled").await? {
        return Ok(Vec::new());
    }
    Ok(queries::list_disabled_agents::Query
        .run(db)
        .await?
        .into_iter()
        .map(|row| row.agent_id)
        .collect())
}

pub(super) async fn role_selection(
    db: &mut SqliteConnection,
    role: &str,
) -> Outcome<Option<AgentSelection>> {
    if !table_exists(db, "agent_role_preferences").await? {
        return Ok(None);
    }
    let row = queries::get_agent_role_preference::Query { role }
        .run(db)
        .await?;
    decode_selection(row.map(|row| row.selection_json))
}

async fn saved_preferences(
    db: &mut SqliteConnection,
) -> Outcome<queries::get_agent_preferences::Row> {
    queries::get_agent_preferences::Query
        .run(db)
        .await?
        .ok_or(Fault::Store)
}

async fn revision(db: &mut SqliteConnection) -> Outcome<u32> {
    u32::try_from(saved_preferences(db).await?.revision).map_err(|_| Fault::Store)
}

pub(super) async fn preferences(db: &mut SqliteConnection) -> Outcome<AgentPreferences> {
    let saved = saved_preferences(db).await?;
    let revision = u32::try_from(saved.revision).map_err(|_| Fault::Store)?;
    let default_selection = decode_selection(saved.default_selection)?;
    let agents = queries::list_agent_rankings::Query
        .run(&mut *db)
        .await?
        .into_iter()
        .map(|row| {
            Ok(AgentPreference {
                agent_id: row.agent_id,
                pinned: row.pinned != 0,
                explicit_selections: u32::try_from(row.explicit_selections)
                    .map_err(|_| Fault::Store)?,
            })
        })
        .collect::<Outcome<_>>()?;
    Ok(AgentPreferences {
        revision,
        default_selection,
        plan_selection: role_selection(db, "plan").await?,
        verify_selection: role_selection(db, "verify").await?,
        agents,
        disabled_agent_ids: disabled_runtimes(db).await?,
    })
}

async fn readiness(
    db: &mut SqliteConnection,
    catalog: &AgentCatalog,
    agent: &AgentDescriptor,
    selected: Option<&AgentSelection>,
    disabled: &[String],
    auth_required: &[String],
) -> AgentRoleReadiness {
    use AgentRoleReadiness::*;
    if disabled.contains(&agent.agent_id) {
        return RuntimeUnavailable;
    }
    if !read_only_policy(&agent.agent_id) {
        return PolicyUnsupported;
    }
    match agent.availability {
        AgentAvailability::Unsupported => return AdapterIncompatible,
        AgentAvailability::Unavailable if auth_required.contains(&agent.agent_id) => {
            return AuthenticationRequired;
        }
        AgentAvailability::Unavailable => return RuntimeUnavailable,
        AgentAvailability::Available => {}
    }
    if let Some(selection) = selected.filter(|s| s.configuration.agent_id == agent.agent_id)
        && validation::selection(db, catalog, selection, true)
            .await
            .is_err()
    {
        return SelectionUnavailable;
    }
    AuthenticationUnverified
}

pub(super) async fn role_capabilities(
    db: &mut SqliteConnection,
    discovery: &Discovery,
) -> Outcome<AgentRoleCapabilities> {
    let plan = match role_selection(db, "plan").await? {
        some @ Some(_) => some,
        None => decode_selection(saved_preferences(db).await?.default_selection)?
            .filter(|selection| read_only_policy(&selection.configuration.agent_id)),
    };
    let verify = role_selection(db, "verify").await?;
    let disabled = disabled_runtimes(db).await?;
    let (catalog, auth_required) = discovery.role_catalog(disabled.clone()).await?;
    let mut agents = Vec::with_capacity(catalog.agents.len());
    for agent in &catalog.agents {
        let plan = readiness(
            db,
            &catalog,
            agent,
            plan.as_ref(),
            &disabled,
            &auth_required,
        )
        .await;
        let verify = readiness(
            db,
            &catalog,
            agent,
            verify.as_ref(),
            &disabled,
            &auth_required,
        )
        .await;
        agents.push(AgentRoleCapability {
            agent_id: agent.agent_id.clone(),
            plan,
            verify,
        });
    }
    Ok(AgentRoleCapabilities { agents })
}

// Identity covers all mutation routes in this service. A prior preference write
// replays the CURRENT view; only profile creation returns the original profile.
enum Replay {
    Fresh,
    Preferences,
    Profile(String),
}

async fn replay(
    db: &mut SqliteConnection,
    id: &str,
    route: &str,
    payload: &str,
) -> Outcome<Replay> {
    let existing = queries::get_agent_operation::Query { request_id: id }
        .run(db)
        .await?;
    match existing {
        None => Ok(Replay::Fresh),
        Some(row) if row.action == route && row.payload == payload => {
            Ok(row.profile_id.map_or(Replay::Preferences, Replay::Profile))
        }
        Some(_) => Err(Fault::Conflict),
    }
}

async fn record(
    db: &mut SqliteConnection,
    id: &str,
    route: &str,
    payload: &str,
    profile_id: Option<&str>,
) -> Outcome<()> {
    queries::insert_agent_operation::Query {
        request_id: id,
        action: route,
        payload,
        profile_id,
    }
    .run(db)
    .await?;
    Ok(())
}

pub(super) async fn create(
    db: &mut SqliteConnection,
    discovery: &Discovery,
    mut input: CreateAgentProfile,
) -> Outcome<(bool, AgentProfile)> {
    validation::uuid(&mut input.request_id)?;
    let body = encode(&input)?;
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    match replay(&mut tx, &input.request_id, "profile", &body).await? {
        Replay::Profile(id) => {
            let stored = queries::get_agent_profile::Query { profile_id: &id }
                .run(&mut *tx)
                .await?
                .ok_or(Fault::Store)?;
            let profile = profile(stored.profile_id, stored.name, &stored.configuration)?;
            return Ok((false, profile));
        }
        Replay::Preferences => return Err(Fault::Store),
        Replay::Fresh => {}
    }
    if input.name.len() > 128 {
        return Err(Fault::TooLarge);
    }
    if input.name.trim().is_empty() || input.name.chars().any(char::is_control) {
        return Err(Fault::Invalid);
    }
    let catalog = discovery.catalog().await?;
    validation::configuration(&mut tx, &input.selection, &catalog, false).await?;
    let count = queries::count_agent_profiles::Query
        .run(&mut *tx)
        .await?
        .total;
    if count >= 128 {
        return Err(Fault::ProfileLimit);
    }
    let profile = AgentProfile {
        profile_id: Uuid::new_v4().to_string(),
        name: input.name,
        selection: input.selection,
    };
    queries::insert_agent_profile::Query {
        profile_id: &profile.profile_id,
        name: &profile.name,
        configuration: &encode(&profile.selection)?,
    }
    .run(&mut *tx)
    .await?;
    record(
        &mut tx,
        &input.request_id,
        "profile",
        &body,
        Some(&profile.profile_id),
    )
    .await?;
    tx.commit().await?;
    Ok((true, profile))
}

async fn bump(db: &mut SqliteConnection) -> Outcome<()> {
    if queries::bump_agent_preferences_revision::Query
        .run(db)
        .await?
        != 1
    {
        return Err(Fault::Exhausted);
    }
    Ok(())
}

pub(super) async fn update(
    db: &mut SqliteConnection,
    discovery: &Discovery,
    mut input: UpdateAgentPreferences,
) -> Outcome<AgentPreferences> {
    validation::uuid(&mut input.request_id)?;
    if let Some(id) = input
        .default_selection
        .as_mut()
        .and_then(|s| s.profile_id.as_mut())
    {
        validation::uuid(id)?;
    }
    for selection in [&mut input.plan_selection, &mut input.verify_selection]
        .into_iter()
        .filter_map(|update| update.as_mut().and_then(Option::as_mut))
    {
        if let Some(id) = selection.profile_id.as_mut() {
            validation::uuid(id)?;
        }
    }
    input.pinned_agent_ids.sort_unstable();
    let body = encode(&input)?;
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    if !matches!(
        replay(&mut tx, &input.request_id, "preferences", &body).await?,
        Replay::Fresh
    ) {
        return preferences(&mut tx).await;
    }
    if input.expected_revision != revision(&mut tx).await? {
        return Err(Fault::Stale);
    }
    let catalog = discovery.catalog().await?;
    if let Some(change) = &input.runtime_enablement {
        validation::agent_id(&change.agent_id)?;
        if !catalog.agents.iter().any(|a| a.agent_id == change.agent_id) {
            return Err(Fault::Unknown);
        }
        if change.enabled {
            queries::enable_agent::Query {
                agent_id: &change.agent_id,
            }
            .run(&mut *tx)
            .await?;
        } else {
            queries::disable_agent::Query {
                agent_id: &change.agent_id,
            }
            .run(&mut *tx)
            .await?;
        }
        // Enablement can change even when saved profile or model metadata is stale.
        bump(&mut tx).await?;
        record(&mut tx, &input.request_id, "preferences", &body, None).await?;
        let result = preferences(&mut tx).await?;
        tx.commit().await?;
        return Ok(result);
    }
    if let Some(selection) = &input.default_selection {
        validation::selection(&mut tx, &catalog, selection, false).await?;
    }
    for selection in [&input.plan_selection, &input.verify_selection]
        .into_iter()
        .filter_map(|update| update.as_ref().and_then(Option::as_ref))
    {
        validation::selection(&mut tx, &catalog, selection, false).await?;
        if !read_only_policy(&selection.configuration.agent_id) {
            return Err(Fault::Unsupported);
        }
    }
    if input.pinned_agent_ids.len() > 128 || input.pinned_agent_ids.windows(2).any(|w| w[0] == w[1])
    {
        return Err(Fault::Invalid);
    }
    for id in &input.pinned_agent_ids {
        validation::agent_id(id)?;
        if !catalog.agents.iter().any(|a| &a.agent_id == id) {
            // A disappearing runtime must not make a previously pinned ID impossible to keep.
            let pinned = queries::agent_is_pinned::Query { agent_id: id }
                .run(&mut *tx)
                .await?
                .pinned;
            if !pinned {
                return Err(Fault::Unknown);
            }
        }
    }
    bump(&mut tx).await?;
    let default = input.default_selection.as_ref().map(encode).transpose()?;
    queries::set_agent_default::Query {
        default_selection: default.as_deref(),
    }
    .run(&mut *tx)
    .await?;
    for (role, update) in [
        ("plan", &input.plan_selection),
        ("verify", &input.verify_selection),
    ] {
        match update {
            Some(Some(selection)) => {
                queries::set_agent_role_preference::Query {
                    role,
                    selection_json: &encode(selection)?,
                }
                .run(&mut *tx)
                .await?;
            }
            Some(None) => {
                queries::delete_agent_role_preference::Query { role }
                    .run(&mut *tx)
                    .await?;
            }
            None => {}
        }
    }
    queries::clear_agent_pins::Query.run(&mut *tx).await?;
    for id in &input.pinned_agent_ids {
        queries::pin_agent::Query { agent_id: id }
            .run(&mut *tx)
            .await?;
    }
    queries::delete_unused_agent_rankings::Query
        .run(&mut *tx)
        .await?;
    record(&mut tx, &input.request_id, "preferences", &body, None).await?;
    let result = preferences(&mut tx).await?;
    tx.commit().await?;
    Ok(result)
}

pub(super) async fn select(
    db: &mut SqliteConnection,
    discovery: &Discovery,
    mut input: RecordAgentSelection,
) -> Outcome<AgentPreferences> {
    validation::uuid(&mut input.request_id)?;
    if let Some(id) = &mut input.selection.profile_id {
        validation::uuid(id)?;
    }
    let body = encode(&input)?;
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    if !matches!(
        replay(&mut tx, &input.request_id, "selection", &body).await?,
        Replay::Fresh
    ) {
        return preferences(&mut tx).await;
    }
    let catalog = discovery.catalog().await?;
    validation::selection(&mut tx, &catalog, &input.selection, false).await?;
    bump(&mut tx).await?;
    queries::increment_agent_selections::Query {
        agent_id: &input.selection.configuration.agent_id,
    }
    .run(&mut *tx)
    .await?;
    record(&mut tx, &input.request_id, "selection", &body, None).await?;
    let result = preferences(&mut tx).await?;
    tx.commit().await?;
    Ok(result)
}
