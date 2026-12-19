use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use sakti_protocol::{
    AgentAvailability, AgentPreference, AgentPreferences, AgentProfile, AgentProfiles,
    AgentRoleCapabilities, AgentRoleCapability, AgentRoleReadiness, CreateAgentProfile,
    RecordAgentSelection, UpdateAgentPreferences,
};
use serde::Serialize;
use uuid::Uuid;

use super::{Discovery, Fault, Outcome, validation};

fn encode(value: &impl Serialize) -> Outcome<String> {
    serde_json::to_string(value).map_err(|_| Fault::Store)
}

fn profile_row(row: &Row<'_>) -> rusqlite::Result<AgentProfile> {
    let json: String = row.get(2)?;
    let selection = serde_json::from_str(&json).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(AgentProfile {
        profile_id: row.get(0)?,
        name: row.get(1)?,
        selection,
    })
}

pub(super) fn profiles(db: &Connection) -> Outcome<AgentProfiles> {
    let mut query =
        db.prepare("SELECT profile_id,name,configuration FROM agents_profiles ORDER BY sequence")?;
    let profiles = query
        .query_map([], profile_row)?
        .collect::<Result<_, _>>()?;
    Ok(AgentProfiles { profiles })
}

pub(super) fn preferences(db: &Connection) -> Outcome<AgentPreferences> {
    let (revision, raw): (u32, Option<String>) = db.query_row(
        "SELECT revision,default_selection FROM agents_preferences WHERE singleton=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let default_selection = raw
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(|_| Fault::Store)?;
    let mut query = db.prepare("SELECT agent_id,pinned,explicit_selections FROM agents_ranking
        WHERE pinned=1 OR explicit_selections>0 ORDER BY pinned DESC,explicit_selections DESC,agent_id ASC")?;
    let agents = query
        .query_map([], |r| {
            Ok(AgentPreference {
                agent_id: r.get(0)?,
                pinned: r.get(1)?,
                explicit_selections: r.get(2)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(AgentPreferences {
        revision,
        default_selection,
        plan_selection: super::role_selection(db, "plan")?,
        verify_selection: super::role_selection(db, "verify")?,
        agents,
        disabled_agent_ids: super::disabled_runtimes(db)?,
    })
}

pub(super) fn role_capabilities(
    db: &Connection,
    discovery: &Discovery,
) -> Outcome<AgentRoleCapabilities> {
    let plan = super::plan_preference(db)?;
    let verify = super::role_selection(db, "verify")?;
    let catalog = discovery.catalog();
    let disabled = super::disabled_runtimes(db)?;
    let mut agents = Vec::with_capacity(catalog.agents.len());
    for agent in &catalog.agents {
        let readiness = |selected: Option<&sakti_protocol::AgentSelection>| {
            use AgentRoleReadiness::*;
            if disabled.contains(&agent.agent_id) {
                RuntimeUnavailable
            } else if !super::read_only_policy(&agent.agent_id) {
                PolicyUnsupported
            } else if agent.availability == AgentAvailability::Unsupported {
                AdapterIncompatible
            } else if agent.availability != AgentAvailability::Available {
                if crate::catalog::requires_auth(&discovery.0, &agent.agent_id) {
                    AuthenticationRequired
                } else {
                    RuntimeUnavailable
                }
            } else if selected
                .filter(|s| s.configuration.agent_id == agent.agent_id)
                .is_some_and(|s| {
                    !matches!(
                        super::read_only_selection_available(db, &catalog, s),
                        Ok(true)
                    )
                })
            {
                SelectionUnavailable
            } else {
                AuthenticationUnverified
            }
        };
        agents.push(AgentRoleCapability {
            agent_id: agent.agent_id.clone(),
            plan: readiness(plan.as_ref()),
            verify: readiness(verify.as_ref()),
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

fn replay(db: &Connection, id: &str, route: &str, payload: &str) -> Outcome<Replay> {
    let existing: Option<(String, String, Option<String>)> = db
        .query_row(
            "SELECT action,payload,profile_id FROM agents_operations WHERE request_id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    match existing {
        None => Ok(Replay::Fresh),
        Some((action, body, profile)) if action == route && body == payload => {
            Ok(profile.map_or(Replay::Preferences, Replay::Profile))
        }
        Some(_) => Err(Fault::Conflict),
    }
}

fn record(
    db: &Connection,
    id: &str,
    route: &str,
    payload: &str,
    profile: Option<&str>,
) -> Outcome<()> {
    db.execute(
        "INSERT INTO agents_operations(request_id,action,payload,profile_id) VALUES(?,?,?,?)",
        params![id, route, payload, profile],
    )?;
    Ok(())
}

pub(super) fn create(
    db: &mut Connection,
    discovery: &Discovery,
    mut input: CreateAgentProfile,
) -> Outcome<(bool, AgentProfile)> {
    validation::uuid(&mut input.request_id)?;
    let body = encode(&input)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    match replay(&tx, &input.request_id, "profile", &body)? {
        Replay::Profile(id) => {
            let profile = tx.query_row(
                "SELECT profile_id,name,configuration FROM agents_profiles WHERE profile_id=?",
                [&id],
                profile_row,
            )?;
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
    validation::configuration(&tx, &input.selection, &discovery.catalog(), false)?;
    let count: usize = tx.query_row("SELECT count(*) FROM agents_profiles", [], |r| r.get(0))?;
    if count >= 128 {
        return Err(Fault::ProfileLimit);
    }
    let profile = AgentProfile {
        profile_id: Uuid::new_v4().to_string(),
        name: input.name,
        selection: input.selection,
    };
    tx.execute(
        "INSERT INTO agents_profiles(profile_id,name,configuration) VALUES(?,?,?)",
        params![
            profile.profile_id,
            profile.name,
            encode(&profile.selection)?
        ],
    )?;
    record(
        &tx,
        &input.request_id,
        "profile",
        &body,
        Some(&profile.profile_id),
    )?;
    tx.commit()?;
    Ok((true, profile))
}

fn bump(db: &Connection) -> Outcome<()> {
    if db.execute(
        "UPDATE agents_preferences SET revision=revision+1
        WHERE singleton=1 AND revision<4294967295",
        [],
    )? != 1
    {
        return Err(Fault::Exhausted);
    }
    Ok(())
}

pub(super) fn update(
    db: &mut Connection,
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
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !matches!(
        replay(&tx, &input.request_id, "preferences", &body)?,
        Replay::Fresh
    ) {
        return preferences(&tx);
    }
    let revision: u32 = tx.query_row(
        "SELECT revision FROM agents_preferences WHERE singleton=1",
        [],
        |r| r.get(0),
    )?;
    if input.expected_revision != revision {
        return Err(Fault::Stale);
    }
    let catalog = discovery.catalog();
    if let Some(change) = &input.runtime_enablement {
        validation::agent_id(&change.agent_id)?;
        if !catalog.agents.iter().any(|a| a.agent_id == change.agent_id) {
            return Err(Fault::Unknown);
        }
        if change.enabled {
            tx.execute(
                "DELETE FROM agents_disabled WHERE agent_id=?",
                [&change.agent_id],
            )?;
        } else {
            tx.execute(
                "INSERT OR IGNORE INTO agents_disabled VALUES(?)",
                [&change.agent_id],
            )?;
        }
        // Enablement can change even when saved profile or model metadata is stale.
        bump(&tx)?;
        record(&tx, &input.request_id, "preferences", &body, None)?;
        let result = preferences(&tx)?;
        tx.commit()?;
        return Ok(result);
    }
    if let Some(selection) = &input.default_selection {
        validation::selection(&tx, &catalog, selection, false)?;
    }
    for selection in [&input.plan_selection, &input.verify_selection]
        .into_iter()
        .filter_map(|update| update.as_ref().and_then(Option::as_ref))
    {
        validation::selection(&tx, &catalog, selection, false)?;
        if !super::read_only_policy(&selection.configuration.agent_id) {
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
            let pinned: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM agents_ranking WHERE agent_id=? AND pinned=1)",
                [id],
                |r| r.get(0),
            )?;
            if !pinned {
                return Err(Fault::Unknown);
            }
        }
    }
    bump(&tx)?;
    let default = input.default_selection.as_ref().map(encode).transpose()?;
    tx.execute(
        "UPDATE agents_preferences SET default_selection=? WHERE singleton=1",
        [default],
    )?;
    for (role, update) in [
        ("plan", &input.plan_selection),
        ("verify", &input.verify_selection),
    ] {
        match update {
            Some(Some(selection)) => {
                tx.execute(
                    "INSERT INTO agent_role_preferences(role,selection_json) VALUES(?,?)
                     ON CONFLICT(role) DO UPDATE SET selection_json=excluded.selection_json",
                    params![role, encode(selection)?],
                )?;
            }
            Some(None) => {
                tx.execute("DELETE FROM agent_role_preferences WHERE role=?", [role])?;
            }
            None => {}
        }
    }
    tx.execute("UPDATE agents_ranking SET pinned=0 WHERE pinned=1", [])?;
    for id in &input.pinned_agent_ids {
        tx.execute(
            "INSERT INTO agents_ranking(agent_id,pinned) VALUES(?,1)
            ON CONFLICT(agent_id) DO UPDATE SET pinned=1",
            [id],
        )?;
    }
    tx.execute(
        "DELETE FROM agents_ranking WHERE pinned=0 AND explicit_selections=0",
        [],
    )?;
    record(&tx, &input.request_id, "preferences", &body, None)?;
    let result = preferences(&tx)?;
    tx.commit()?;
    Ok(result)
}

pub(super) fn select(
    db: &mut Connection,
    discovery: &Discovery,
    mut input: RecordAgentSelection,
) -> Outcome<AgentPreferences> {
    validation::uuid(&mut input.request_id)?;
    if let Some(id) = &mut input.selection.profile_id {
        validation::uuid(id)?;
    }
    let body = encode(&input)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !matches!(
        replay(&tx, &input.request_id, "selection", &body)?,
        Replay::Fresh
    ) {
        return preferences(&tx);
    }
    validation::selection(&tx, &discovery.catalog(), &input.selection, false)?;
    bump(&tx)?;
    tx.execute("INSERT INTO agents_ranking(agent_id,explicit_selections) VALUES(?,1)
        ON CONFLICT(agent_id) DO UPDATE SET explicit_selections=min(explicit_selections+1,4294967295)",
        [&input.selection.configuration.agent_id])?;
    record(&tx, &input.request_id, "selection", &body, None)?;
    let result = preferences(&tx)?;
    tx.commit()?;
    Ok(result)
}
