//! Discovery and persisted explicit choices, without execution or process-lock authority.

mod discovery;
mod http;
mod store;
mod validation;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use rusqlite::{Connection, OpenFlags};
use sakti_protocol::{AgentCatalog, AgentPreferences, AgentSelection};

pub(crate) use http::router;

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
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    db.pragma_update(None, "foreign_keys", true)?;
    Ok(db)
}

pub(crate) fn open(data_dir: &Path) -> Result<Agents, String> {
    let discovery = Discovery::from_env(data_dir);
    with_discovery(data_dir, discovery.vibe, discovery.search)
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

pub(crate) fn with_discovery(
    root: &Path,
    vibe: PathBuf,
    search: Vec<PathBuf>,
) -> Result<Agents, String> {
    open_with(root, Discovery { vibe, search }).map_err(|e| e.code().to_owned())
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
        let state = Arc::clone(&self.0);
        tokio::task::spawn_blocking(move || state.discovery.catalog())
            .await
            .map_err(|_| Fault::Store.code().to_owned())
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
