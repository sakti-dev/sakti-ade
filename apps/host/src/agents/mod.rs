//! Discovery and persisted explicit choices, without execution or process-lock authority.

mod discovery;
mod http;
pub(crate) mod model_preferences;
mod store;
mod validation;

use crate::db;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use rusqlite::Connection;
use sakti_protocol::{AgentCatalog, AgentPreferences, AgentSelection};

pub(crate) use http::router;

// Keep readiness and preference validation on the same policy allowlist.
// Detection is not a login or model prompt. Every adapter still proves role
// policy, executable, configuration and authentication before dispatch.
fn read_only_policy(agent: &str) -> bool {
    cfg!(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )) && matches!(agent, "mistral-vibe" | "pi" | "codex")
}

pub(crate) fn disabled_runtimes(db: &Connection) -> rusqlite::Result<Vec<String>> {
    // Standalone Plan and older service fixtures have no enablement table.
    let installed: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='agents_disabled')",
        [],
        |row| row.get(0),
    )?;
    if !installed {
        return Ok(Vec::new());
    }
    db.prepare("SELECT agent_id FROM agents_disabled ORDER BY agent_id")?
        .query_map([], |row| row.get(0))?
        .collect()
}

pub(crate) fn runtime_enabled(db: &Connection, agent: &str) -> rusqlite::Result<bool> {
    Ok(!disabled_runtimes(db)?.iter().any(|id| id == agent))
}

pub(crate) fn read_only_selection_available(
    db: &Connection,
    catalog: &AgentCatalog,
    selection: &AgentSelection,
) -> rusqlite::Result<bool> {
    if !read_only_policy(&selection.configuration.agent_id) {
        return Ok(false);
    }
    match validation::selection(db, catalog, selection, true) {
        Ok(()) => Ok(true),
        Err(Fault::Store) => Err(rusqlite::Error::InvalidQuery),
        Err(_) => Ok(false),
    }
}

pub(crate) fn role_selection(
    db: &Connection,
    role: &str,
) -> rusqlite::Result<Option<AgentSelection>> {
    use rusqlite::{Error, OptionalExtension};

    let installed: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema
                       WHERE type='table' AND name='agent_role_preferences')",
        [],
        |r| r.get(0),
    )?;
    if !installed {
        return Ok(None);
    }
    let raw: Option<String> = db
        .query_row(
            "SELECT selection_json FROM agent_role_preferences WHERE role=?",
            [role],
            |r| r.get(0),
        )
        .optional()?;
    raw.as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(|_| Error::InvalidQuery)
}

pub(crate) fn plan_preference(db: &Connection) -> rusqlite::Result<Option<AgentSelection>> {
    if let Some(selection) = role_selection(db, "plan")? {
        return Ok(Some(selection));
    }
    // The standalone Plan service can start before agent preferences exist.
    let installed: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema
                       WHERE type='table' AND name='agents_preferences')",
        [],
        |row| row.get(0),
    )?;
    if !installed {
        return Ok(None);
    }
    let saved: Option<String> = db.query_row(
        "SELECT default_selection FROM agents_preferences WHERE singleton=1",
        [],
        |row| row.get(0),
    )?;
    let choice: Option<AgentSelection> = saved
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(|_| rusqlite::Error::InvalidQuery)?;
    Ok(choice.filter(|selection| read_only_policy(&selection.configuration.agent_id)))
}

use discovery::Discovery;

#[derive(Clone)]
pub(crate) struct Agents(Arc<State>);

struct State {
    database: PathBuf,
    discovery: Discovery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    Invalid,
    Conflict,
    Stale,
    TooLarge,
    Unknown,
    Unavailable,
    Unsupported,
    ProfileMismatch,
    Store,
    ProfileLimit,
    Exhausted,
}

impl Fault {
    fn code(self) -> &'static str {
        match self {
            Self::Invalid => "invalid_request",
            Self::Conflict => "request_id_conflict",
            Self::Stale => "stale_revision",
            Self::TooLarge => "request_too_large",
            Self::Unknown => "unknown_agent",
            Self::Unavailable => "agent_unavailable",
            Self::Unsupported => "unsupported_configuration",
            Self::ProfileMismatch => "profile_mismatch",
            Self::Store => "store_unavailable",
            Self::ProfileLimit => "profile_limit_reached",
            Self::Exhausted => "revision_exhausted",
        }
    }
}

impl From<rusqlite::Error> for Fault {
    fn from(_: rusqlite::Error) -> Self {
        Self::Store
    }
}

type Outcome<T> = Result<T, Fault>;

fn connect(path: &Path) -> Outcome<Connection> {
    // Never create an empty Host database as a side effect of service startup.
    db::open(path, db::Policy::PlanOrAgents).map_err(Into::into)
}

pub(crate) fn open(data_dir: &Path) -> Result<Agents, String> {
    open_with(data_dir, Discovery(data_dir.to_owned())).map_err(|e| e.code().to_owned())
}

fn open_with(root: &Path, discovery: Discovery) -> Outcome<Agents> {
    let database = root.join("host.sqlite3");
    let db = connect(&database)?;
    db.query_row(
        "SELECT revision, default_selection FROM agents_preferences WHERE singleton=1",
        [],
        |r| r.get::<_, u32>(0),
    )?;
    db.prepare("SELECT profile_id,name,configuration,sequence FROM agents_profiles")?;
    db.prepare("SELECT agent_id,pinned,explicit_selections FROM agents_ranking")?;
    db.prepare("SELECT request_id,action,payload,profile_id FROM agents_operations")?;
    Ok(Agents(Arc::new(State {
        database,
        discovery,
    })))
}

impl Agents {
    async fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Connection, &Discovery) -> Outcome<T> + Send + 'static,
    ) -> Outcome<T> {
        let state = Arc::clone(&self.0);
        tokio::task::spawn_blocking(move || {
            let mut db = connect(&state.database)?;
            f(&mut db, &state.discovery)
        })
        .await
        .map_err(|_| Fault::Store)?
    }

    pub(crate) async fn catalog(&self) -> Result<AgentCatalog, String> {
        self.run(|db, discovery| {
            let mut catalog = discovery.catalog();
            let disabled = disabled_runtimes(db)?;
            for agent in &mut catalog.agents {
                if disabled.contains(&agent.agent_id) {
                    agent.availability = sakti_protocol::AgentAvailability::Unavailable;
                }
            }
            Ok(catalog)
        })
        .await
        .map_err(|error| error.code().to_owned())
    }

    pub(crate) async fn preferences(&self) -> Result<AgentPreferences, String> {
        self.read_preferences()
            .await
            .map_err(|e| e.code().to_owned())
    }

    async fn read_preferences(&self) -> Outcome<AgentPreferences> {
        self.run(|db, _| {
            let tx = db.transaction()?;
            store::preferences(&tx)
        })
        .await
    }

    pub(crate) async fn validate(
        &self,
        mut selection: AgentSelection,
        for_execution: bool,
    ) -> Result<AgentSelection, String> {
        self.run(move |db, discover| {
            if let Some(id) = selection.profile_id.as_mut() {
                validation::uuid(id)?;
            }
            validation::selection(db, &discover.catalog(), &selection, for_execution)?;
            Ok(selection)
        })
        .await
        .map_err(|e| e.code().to_owned())
    }
}
