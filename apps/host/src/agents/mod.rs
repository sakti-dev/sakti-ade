//! Discovery and persisted explicit choices, without execution or process-lock authority.

mod discovery;
mod http;
pub(crate) mod model_preferences;
#[rustfmt::skip]
#[allow(dead_code, reason = "Reylo generates additional query methods")]
#[allow(clippy::clone_on_copy, reason = "Reylo 0.13 clones borrowed query parameters")]
#[path = "agent_queries.rs"]
mod queries;
mod store;
pub(crate) mod subagent_selection;
mod validation;

use crate::db;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use reylo::sqlx::{self, Connection as _, SqliteConnection};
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

#[cfg_attr(
    test,
    allow(
        dead_code,
        reason = "Only the joined Host uses asynchronous Plan selection"
    )
)]
pub(crate) async fn plan_runtime_enabled(
    db: &mut SqliteConnection,
    agent: &str,
) -> sqlx::Result<bool> {
    store::disabled_runtimes(db)
        .await
        .map(|disabled| !disabled.iter().any(|id| id == agent))
        .map_err(|_| sqlx::Error::Protocol("Could not read runtime enablement".into()))
}

#[cfg_attr(
    test,
    allow(
        dead_code,
        reason = "Only the joined Host uses asynchronous Plan selection"
    )
)]
pub(crate) async fn plan_selection_available(
    db: &mut SqliteConnection,
    catalog: &AgentCatalog,
    selection: &AgentSelection,
) -> sqlx::Result<bool> {
    if !read_only_policy(&selection.configuration.agent_id) {
        return Ok(false);
    }
    match validation::selection(db, catalog, selection, true).await {
        Ok(()) => Ok(true),
        Err(Fault::Store) => Err(sqlx::Error::Protocol(
            "Could not validate Plan selection".into(),
        )),
        Err(_) => Ok(false),
    }
}

#[cfg_attr(
    test,
    allow(
        dead_code,
        reason = "Only the joined Host uses asynchronous Plan selection"
    )
)]
pub(crate) async fn current_plan_preference(
    db: &mut SqliteConnection,
) -> sqlx::Result<Option<AgentSelection>> {
    if let Some(selection) = store::role_selection(db, "plan")
        .await
        .map_err(|_| sqlx::Error::Protocol("Could not read Plan model preference".into()))?
    {
        return Ok(Some(selection));
    }
    let row = queries::get_agent_preferences::Query
        .run(db)
        .await?
        .ok_or(sqlx::Error::RowNotFound)?;
    let selection: Option<AgentSelection> = row
        .default_selection
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(|error| sqlx::Error::Decode(Box::new(error)))?;
    Ok(selection.filter(|selection| read_only_policy(&selection.configuration.agent_id)))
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

impl From<reylo::sqlx::Error> for Fault {
    fn from(_: reylo::sqlx::Error) -> Self {
        Self::Store
    }
}

type Outcome<T> = Result<T, Fault>;

pub(crate) async fn open(data_dir: &Path) -> Result<Agents, String> {
    let service = Agents(Arc::new(State {
        database: data_dir.join("host.sqlite3"),
        discovery: Discovery(data_dir.to_owned()),
    }));
    async {
        let mut db = service.connect().await?;
        store::check(&mut db).await
    }
    .await
    .map_err(|fault| fault.code().to_owned())?;
    Ok(service)
}

impl Agents {
    async fn connect(&self) -> Outcome<SqliteConnection> {
        db::connect_plan_or_agents(&self.0.database)
            .await
            .map_err(Into::into)
    }

    pub(crate) async fn catalog(&self) -> Result<AgentCatalog, String> {
        async {
            let mut db = self.connect().await?;
            let mut catalog = self.0.discovery.catalog().await?;
            let disabled = store::disabled_runtimes(&mut db).await?;
            for agent in &mut catalog.agents {
                if disabled.contains(&agent.agent_id) {
                    agent.availability = sakti_protocol::AgentAvailability::Unavailable;
                }
            }
            Ok::<_, Fault>(catalog)
        }
        .await
        .map_err(|error| error.code().to_owned())
    }

    pub(crate) async fn preferences(&self) -> Result<AgentPreferences, String> {
        self.read_preferences()
            .await
            .map_err(|e| e.code().to_owned())
    }

    async fn read_preferences(&self) -> Outcome<AgentPreferences> {
        let mut db = self.connect().await?;
        let mut tx = db.begin().await?;
        let preferences = store::preferences(&mut tx).await?;
        tx.commit().await?;
        Ok(preferences)
    }

    pub(crate) async fn validate(
        &self,
        mut selection: AgentSelection,
        for_execution: bool,
    ) -> Result<AgentSelection, String> {
        async {
            let mut db = self.connect().await?;
            if let Some(id) = selection.profile_id.as_mut() {
                validation::uuid(id)?;
            }
            let catalog = self.0.discovery.catalog().await?;
            validation::selection(&mut db, &catalog, &selection, for_execution).await?;
            Ok::<_, Fault>(selection)
        }
        .await
        .map_err(|e| e.code().to_owned())
    }
}
