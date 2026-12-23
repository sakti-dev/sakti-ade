//! Exercise the standalone service exactly where the integrator will attach it.
#[path = "../src/agents/mod.rs"]
mod agents;
#[path = "../src/harnesses/catalog.rs"]
mod catalog;
mod host_database_fixture;
pub(crate) use host_database_fixture::db;

use std::{
    fs,
    net::SocketAddr,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
};

use reylo::sqlx::{
    self, SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use sakti_protocol::{AgentAvailability, AgentSelection};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
};
use uuid::Uuid;

const CATALOG: &str = "/v1/agents";
const PROFILES: &str = "/v1/agent-profiles";
const PREFS: &str = "/v1/agent-preferences";
const PICKS: &str = "/v1/agent-preferences/selections";
const LEGACY_SCHEMA: &str = include_str!("fixtures/schema/agents.sql");
const EMPTY: &str = include_str!("../../../tests/fixtures/protocol/agent/preferences.json");
const CREATE: &str = include_str!("../../../tests/fixtures/protocol/agent/create-profile.json");
const PICK: &str = include_str!("../../../tests/fixtures/protocol/agent/explicit-selection.json");
const UPDATE: &str = include_str!("../../../tests/fixtures/protocol/agent/update-preferences.json");
const VIBE: &str = "mistral-vibe";

fn fixture(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn id() -> String {
    Uuid::new_v4().to_string()
}

struct Host(host_database_fixture::HostDatabase);

impl Host {
    async fn new() -> Self {
        let host = Self(host_database_fixture::HostDatabase::new().await);
        assert!(agents::open(host.root()).await.is_ok());
        host
    }

    fn root(&self) -> &Path {
        self.0.root()
    }

    async fn db(&self) -> SqlitePool {
        self.0.pool().await
    }

    fn executable(&self, name: &str) {
        let path = self.root().join(name);
        fs::write(&path, "#!/bin/sh\nexit 99\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        // Seed a controlled preflight observation; an executable bit alone is never proof.
        let (key, display, availability) = match name {
            "vibe-acp" => (VIBE, "Mistral Vibe", "available"),
            "codex" => ("codex", "Codex", "unsupported"),
            "antigravity" => ("antigravity", "Antigravity", "available"),
            _ => return,
        };
        let m = fs::metadata(&path).unwrap();
        let dir = self.root().join("harnesses").join(key);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("probe.json"), json!({
            "executable":path,"fingerprint":[m.dev(),m.ino(),m.ctime(),m.ctime_nsec()],
            "descriptor":{"agent_id":key,"name":display,"availability":availability,"models":[],"options":[]}
        }).to_string()).unwrap();
    }

    async fn service(&self) -> agents::Agents {
        agents::open(self.root()).await.unwrap()
    }
}

struct Server {
    addr: SocketAddr,
    task: JoinHandle<()>,
}

impl Server {
    async fn start(service: agents::Agents) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            axum::serve(listener, agents::router(service))
                .await
                .unwrap();
        });
        Self { addr, task }
    }

    async fn request(&self, verb: &str, path: &str, input: Option<&Value>) -> (u16, Value) {
        let body = input.map(ToString::to_string).unwrap_or_default();
        let mut stream = TcpStream::connect(self.addr).await.unwrap();
        let message = format!(
            "{verb} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(message.as_bytes()).await.unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        let (headers, body) = response.split_once("\r\n\r\n").unwrap();
        assert!(
            headers
                .lines()
                .any(|l| l.eq_ignore_ascii_case("cache-control: no-store"))
        );
        assert!(
            headers
                .lines()
                .any(|l| l.eq_ignore_ascii_case("content-type: application/json"))
        );
        let status = headers
            .split_ascii_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        (status, fixture(body))
    }

    async fn check(&self, verb: &str, path: &str, input: Option<&Value>, status: u16) -> Value {
        let (actual, body) = self.request(verb, path, input).await;
        assert_eq!(actual, status, "{verb} {path}: {body}");
        body
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[tokio::test]
async fn service_requires_its_schema_and_preserves_existing_rows() {
    let dir = tempfile::tempdir().unwrap();
    assert!(agents::open(dir.path()).await.is_err());
    assert!(!dir.path().join("host.sqlite3").exists());

    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(dir.path().join("host.sqlite3"))
                .create_if_missing(true),
        )
        .await
        .unwrap();
    // Minimal version-two fixture rather than importing sibling workers or
    // invoking another migration owner. Verify their data stays untouched.
    sqlx::raw_sql(
        "CREATE TABLE projects(project_id TEXT PRIMARY KEY, name TEXT, root_path TEXT, common_dir TEXT);
            CREATE TABLE plan_turns(sequence INTEGER PRIMARY KEY, request_id TEXT UNIQUE, status TEXT, user_text TEXT, assistant_text TEXT);
            CREATE TABLE plan_turn_projects(request_id TEXT, project_id TEXT, PRIMARY KEY(request_id,project_id));
            CREATE TABLE explorations(exploration_id TEXT PRIMARY KEY, request_id TEXT UNIQUE);
            INSERT INTO plan_turns(request_id,status,user_text,assistant_text) VALUES('existing','completed','hello','hi');
            PRAGMA user_version=2;",
    )
    .execute(&db)
    .await
    .unwrap();
    assert!(agents::open(dir.path()).await.is_err());
    sqlx::raw_sql(LEGACY_SCHEMA).execute(&db).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, u32>("PRAGMA user_version")
            .fetch_one(&db)
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT assistant_text FROM plan_turns")
            .fetch_one(&db)
            .await
            .unwrap(),
        "hi"
    );
    assert!(agents::open(dir.path()).await.is_ok());
}

#[tokio::test]
async fn truthful_default_only_discovery_and_execution_gate() {
    let host = Host::new().await;
    let service = host.service().await;
    let config = fixture(CREATE)["selection"].clone();
    let selection: AgentSelection =
        serde_json::from_value(fixture(PICK)["selection"].clone()).unwrap();
    assert_eq!(
        service.catalog().await.unwrap().agents[0].availability,
        AgentAvailability::Unavailable
    );
    assert_eq!(
        service.validate(selection.clone(), false).await.unwrap(),
        selection
    );
    assert_eq!(
        service.validate(selection.clone(), true).await.unwrap_err(),
        "agent_unavailable"
    );

    host.executable("vibe-acp");
    let server = Server::start(service.clone()).await;
    assert_eq!(
        server.check("GET", CATALOG, None, 200).await["agents"][2],
        fixture(include_str!(
            "../../../tests/fixtures/protocol/agent/catalog.json"
        ))["agents"][0]
    );
    assert_eq!(
        service.validate(selection.clone(), true).await.unwrap(),
        selection
    );
    assert_eq!(service.preferences().await.unwrap().revision, 0);

    host.executable("codex");
    host.executable("claude");
    let catalog = service.catalog().await.unwrap();
    assert_eq!(
        catalog
            .agents
            .iter()
            .map(|a| a.agent_id.as_str())
            .collect::<Vec<_>>(),
        ["antigravity", "codex", VIBE, "pi"]
    );
    assert_eq!(
        catalog.agents[0].availability,
        AgentAvailability::Unavailable
    );
    assert_eq!(
        catalog.agents[1].availability,
        AgentAvailability::Unsupported
    );
    for (key, value) in [
        ("model", json!("invented")),
        ("options", json!({"tool":"arbitrary"})),
        ("agent_id", json!("codex")),
    ] {
        let mut body = fixture(CREATE);
        body["selection"] = config.clone();
        body["selection"][key] = value;
        assert_eq!(
            server.check("POST", PROFILES, Some(&body), 422).await,
            json!({"code":"unsupported_configuration"})
        );
    }
    fs::remove_file(host.root().join("vibe-acp")).unwrap();
    assert_eq!(
        server
            .check("POST", PROFILES, Some(&fixture(CREATE)), 201)
            .await["selection"],
        config
    );
    assert_eq!(service.preferences().await.unwrap().revision, 0);
}

#[tokio::test]
async fn profile_default_and_manual_pick_are_independent_and_durable() {
    let host = Host::new().await;
    host.executable("vibe-acp");
    host.executable("codex");
    let server = Server::start(host.service().await).await;
    assert_eq!(
        server.check("GET", PROFILES, None, 200).await,
        json!({"profiles":[]})
    );
    assert_eq!(server.check("GET", PREFS, None, 200).await, fixture(EMPTY));

    let create = fixture(CREATE);
    let profile = server.check("POST", PROFILES, Some(&create), 201).await;
    let mut pick = fixture(PICK);
    pick["request_id"] = json!(id());
    pick["selection"]["profile_id"] = profile["profile_id"].clone();
    let (a, b) = tokio::join!(
        server.request("POST", PICKS, Some(&pick)),
        server.request("POST", PICKS, Some(&pick))
    );
    assert_eq!(a, b);
    assert_eq!(a.0, 200);
    assert_eq!(a.1["revision"], 1);
    assert_eq!(a.1["agents"][0]["explicit_selections"], 1);
    assert!(a.1["default_selection"].is_null());

    let mut update = fixture(UPDATE);
    update["expected_revision"] = json!(1);
    update["request_id"] = json!(id());
    update["default_selection"] = pick["selection"].clone();
    update["pinned_agent_ids"] = json!(["codex"]);
    let current = server.check("PUT", PREFS, Some(&update), 200).await;
    assert_eq!(current["revision"], 2);
    assert_eq!(
        current["agents"],
        json!([
            {"agent_id":"codex","pinned":true,"explicit_selections":0},
            {"agent_id":VIBE,"pinned":false,"explicit_selections":1}
        ])
    );
    drop(server);

    let service = host.service().await;
    let server = Server::start(service.clone()).await;
    assert_eq!(
        server.check("GET", PROFILES, None, 200).await,
        json!({"profiles":[profile.clone()]})
    );
    assert_eq!(
        server.check("POST", PROFILES, Some(&create), 200).await,
        profile
    );
    assert_eq!(server.check("GET", PREFS, None, 200).await, current);
    assert_eq!(server.check("POST", PICKS, Some(&pick), 200).await, current);
    assert_eq!(
        server.check("PUT", PREFS, Some(&update), 200).await,
        current
    );
    let mut selection: AgentSelection = serde_json::from_value(pick["selection"].clone()).unwrap();
    selection.profile_id = selection.profile_id.map(|s| s.to_ascii_uppercase());
    assert_eq!(
        serde_json::to_value(service.validate(selection, false).await.unwrap()).unwrap(),
        current["default_selection"]
    );

    update["expected_revision"] = json!(0);
    assert_eq!(
        server.check("PUT", PREFS, Some(&update), 409).await,
        json!({"code":"request_id_conflict"})
    );
    update["request_id"] = json!(id());
    assert_eq!(
        server.check("PUT", PREFS, Some(&update), 409).await,
        json!({"code":"stale_revision"})
    );
    pick["request_id"] = create["request_id"].clone();
    assert_eq!(
        server.check("POST", PICKS, Some(&pick), 409).await,
        json!({"code":"request_id_conflict"})
    );
    pick["request_id"] = json!(id());
    pick["selection"]["profile_id"] = json!(id());
    assert_eq!(
        server.check("POST", PICKS, Some(&pick), 422).await,
        json!({"code":"profile_mismatch"})
    );
    assert_eq!(server.check("GET", PREFS, None, 200).await, current);
}

#[tokio::test]
async fn rejects_malformed_budget_overflow_and_exhaustion_atomically() {
    let host = Host::new().await;
    let server = Server::start(host.service().await).await;
    for (key, value, code, status) in [
        ("request_id", json!("not-a-uuid"), "invalid_request", 400),
        ("name", json!("  "), "invalid_request", 400),
        ("name", json!("a\nb"), "invalid_request", 400),
        ("name", json!("é".repeat(65)), "request_too_large", 413),
        ("name", json!("z".repeat(65536)), "request_too_large", 413),
    ] {
        let mut create = fixture(CREATE);
        create[key] = value;
        assert_eq!(
            server.check("POST", PROFILES, Some(&create), status).await,
            json!({"code":code})
        );
    }
    let mut create = fixture(CREATE);
    create["selection"].as_object_mut().unwrap().remove("model");
    assert_eq!(
        server.check("POST", PROFILES, Some(&create), 400).await,
        json!({"code":"invalid_request"})
    );
    let mut unknown = fixture(UPDATE);
    unknown["default_selection"]["configuration"]["agent_id"] = json!("absent");
    assert_eq!(
        server.check("PUT", PREFS, Some(&unknown), 422).await,
        json!({"code":"unknown_agent"})
    );

    let db = host.db().await;
    sqlx::query("INSERT INTO agents_ranking(agent_id,explicit_selections) VALUES(?,4294967295)")
        .bind(VIBE)
        .execute(&db)
        .await
        .unwrap();
    let pick = fixture(PICK);
    assert_eq!(
        server.check("POST", PICKS, Some(&pick), 200).await["agents"][0]["explicit_selections"],
        u32::MAX
    );
    sqlx::query("UPDATE agents_preferences SET revision=4294967295")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        server.check("POST", PICKS, Some(&pick), 200).await["revision"],
        u32::MAX
    );
    let mut next = pick.clone();
    next["request_id"] = json!(id());
    assert_eq!(
        server.check("POST", PICKS, Some(&next), 409).await,
        json!({"code":"revision_exhausted"})
    );
    assert_eq!(
        sqlx::query_scalar::<_, u32>("SELECT count(*) FROM agents_operations")
            .fetch_one(&db)
            .await
            .unwrap(),
        1
    );

    sqlx::query(
        "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<128)
        INSERT INTO agents_profiles(profile_id,name,configuration)
        SELECT printf('00000000-0000-4000-8000-%012d',i),'existing',? FROM n",
    )
    .bind(fixture(CREATE)["selection"].to_string())
    .execute(&db)
    .await
    .unwrap();
    let mut create = fixture(CREATE);
    create["request_id"] = json!(id());
    assert_eq!(
        server.check("POST", PROFILES, Some(&create), 409).await,
        json!({"code":"profile_limit_reached"})
    );

    sqlx::query("DROP TABLE agents_operations")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        server.check("POST", PICKS, Some(&pick), 503).await,
        json!({"code":"store_unavailable"})
    );
}

#[tokio::test]
async fn role_settings_distinguish_omission_clear_and_replay() {
    let host = Host::new().await;
    host.executable("vibe-acp");
    let server = Server::start(host.service().await).await;
    let profile = server
        .check("POST", PROFILES, Some(&fixture(CREATE)), 201)
        .await;
    let selected = json!({"configuration":profile["selection"],"profile_id":profile["profile_id"]});
    let mut update = fixture(UPDATE);
    update["request_id"] = json!(id());
    update["expected_revision"] = json!(0);
    update["plan_selection"] = selected.clone();
    update["verify_selection"] = fixture(PICK)["selection"].clone();
    let saved = server.check("PUT", PREFS, Some(&update), 200).await;
    assert_eq!(saved["plan_selection"], selected);
    assert_eq!(saved["verify_selection"], update["verify_selection"]);
    assert_eq!(saved["default_selection"], update["default_selection"]);
    assert_eq!(saved["agents"][0]["explicit_selections"], 0);

    let observation = server
        .check("GET", "/v1/agent-role-capabilities", None, 200)
        .await;
    let observed = observation["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["agent_id"] == VIBE)
        .unwrap();
    assert_eq!(observed["verify"], "authentication_unverified");

    let probe = host.root().join("harnesses/mistral-vibe/probe.json");
    let mut recorded: Value = serde_json::from_slice(&fs::read(&probe).unwrap()).unwrap();
    recorded["descriptor"]["availability"] = json!("unavailable");
    fs::write(&probe, recorded.to_string()).unwrap();
    let observation = server
        .check("GET", "/v1/agent-role-capabilities", None, 200)
        .await;
    assert_eq!(
        observation["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["agent_id"] == VIBE)
            .unwrap()["verify"],
        "authentication_required"
    );
    fs::remove_file(&probe).unwrap();
    let observation = server
        .check("GET", "/v1/agent-role-capabilities", None, 200)
        .await;
    assert_eq!(
        observation["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["agent_id"] == VIBE)
            .unwrap()["verify"],
        "runtime_unavailable"
    );

    let mut old_client = fixture(UPDATE);
    old_client["request_id"] = json!(id());
    old_client["expected_revision"] = saved["revision"].clone();
    let preserved = server.check("PUT", PREFS, Some(&old_client), 200).await;
    assert_eq!(preserved["plan_selection"], saved["plan_selection"]);
    assert_eq!(preserved["verify_selection"], saved["verify_selection"]);
    let mut clear = old_client.clone();
    clear["plan_selection"] = Value::Null;
    assert_eq!(
        server.check("PUT", PREFS, Some(&clear), 409).await["code"],
        "request_id_conflict"
    );
    clear["request_id"] = json!(id());
    clear["expected_revision"] = preserved["revision"].clone();
    let cleared = server.check("PUT", PREFS, Some(&clear), 200).await;
    assert!(cleared["plan_selection"].is_null());
    assert_eq!(cleared["verify_selection"], saved["verify_selection"]);
    assert_eq!(server.check("PUT", PREFS, Some(&clear), 200).await, cleared);

    let mut mismatched = old_client;
    mismatched["request_id"] = json!(id());
    mismatched["expected_revision"] = cleared["revision"].clone();
    mismatched["plan_selection"] = selected;
    mismatched["plan_selection"]["profile_id"] = json!(id());
    assert_eq!(
        server.check("PUT", PREFS, Some(&mismatched), 422).await["code"],
        "profile_mismatch"
    );
    drop(server);
    let reopened = Server::start(host.service().await).await;
    assert_eq!(reopened.check("GET", PREFS, None, 200).await, cleared);
}

#[tokio::test]
async fn available_probe_cannot_grant_plan_or_verify_policy() {
    let host = Host::new().await;
    let server = Server::start(host.service().await).await;
    host.executable("antigravity");
    let probe = host.root().join("harnesses/antigravity/probe.json");
    let mut recorded: Value = serde_json::from_slice(&fs::read(&probe).unwrap()).unwrap();
    recorded["descriptor"]["availability"] = json!("available");
    fs::write(&probe, recorded.to_string()).unwrap();
    let roles = server
        .check("GET", "/v1/agent-role-capabilities", None, 200)
        .await;
    let row = roles["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["agent_id"] == "antigravity")
        .unwrap();
    let before = server.check("GET", PREFS, None, 200).await;
    for role in ["plan", "verify"] {
        assert_eq!(row[role], "policy_unsupported");
        let mut update = json!({"request_id":id(),"expected_revision":before["revision"],
                                "default_selection":null,"pinned_agent_ids":[]});
        update[format!("{role}_selection")] = json!({"profile_id":null,
            "configuration":{"agent_id":"antigravity","model":null,"options":{}}});
        assert_eq!(
            server.check("PUT", PREFS, Some(&update), 422).await["code"],
            "unsupported_configuration"
        );
        assert_eq!(server.check("GET", PREFS, None, 200).await, before);
    }

    // Codex is admitted for Plan and Verify via the restricted stock app-server runner.
    host.executable("codex");
    let codex_probe = host.root().join("harnesses/codex/probe.json");
    let mut codex_recorded: Value =
        serde_json::from_slice(&fs::read(&codex_probe).unwrap()).unwrap();
    codex_recorded["descriptor"]["availability"] = json!("unavailable");
    fs::write(&codex_probe, codex_recorded.to_string()).unwrap();
    let roles = server
        .check("GET", "/v1/agent-role-capabilities", None, 200)
        .await;
    let codex_row = roles["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["agent_id"] == "codex")
        .unwrap();
    assert_eq!(codex_row["plan"], "authentication_required");
    assert_eq!(codex_row["verify"], "authentication_required");

    codex_recorded["descriptor"]["availability"] = json!("available");
    fs::write(&codex_probe, codex_recorded.to_string()).unwrap();
    let roles = server
        .check("GET", "/v1/agent-role-capabilities", None, 200)
        .await;
    let codex_row = roles["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["agent_id"] == "codex")
        .unwrap();
    assert_eq!(codex_row["plan"], "authentication_unverified");
    assert_eq!(codex_row["verify"], "authentication_unverified");
    let current = server.check("GET", PREFS, None, 200).await;
    let choice = json!({"profile_id":null,
        "configuration":{"agent_id":"codex","model":null,"options":{}}});
    let update = json!({"request_id":id(),"expected_revision":current["revision"],
        "default_selection":null,"pinned_agent_ids":[],
        "plan_selection":choice,"verify_selection":choice});
    let saved = server.check("PUT", PREFS, Some(&update), 200).await;
    assert_eq!(saved["plan_selection"], choice);
    assert_eq!(saved["verify_selection"], choice);
}

#[tokio::test]
async fn subagent_provider_catalog_and_admission_share_enablement_and_model_preferences() {
    use agents::subagent_selection::{explicit, list};
    let host = Host::new().await;
    host.executable("vibe-acp");
    host.executable("codex");
    host.executable("antigravity");
    let probe = host.root().join("harnesses/mistral-vibe/probe.json");
    let mut observation: Value = serde_json::from_slice(&fs::read(&probe).unwrap()).unwrap();
    observation["descriptor"]["models"] = json!([
        {"model_id":"provider/valid","name":"Valid"},
        {"model_id":"provider/hidden","name":"Hidden"}
    ]);
    fs::write(probe, observation.to_string()).unwrap();
    let db = host.db().await;
    sqlx::query("INSERT INTO agent_model_preferences VALUES('mistral-vibe',?)")
        .bind(json!({"revision":1,"hidden":["provider/hidden"],"favorites":[],"order":[],"custom":["provider/custom"]}).to_string())
        .execute(&db).await.unwrap();

    let options = list(host.root(), json!({})).await.unwrap();
    assert_eq!(options["providers"].as_array().unwrap().len(), 1);
    assert_eq!(options["providers"][0]["id"], VIBE);
    assert_eq!(
        options["providers"][0]["models"],
        json!([
            {"id":"provider/valid","name":"Valid"},
            {"id":"provider/custom","name":"provider/custom"}
        ])
    );
    for model in ["provider/valid", "provider/custom"] {
        let chosen = explicit(host.root(), VIBE.into(), model.into())
            .await
            .unwrap();
        assert_eq!(chosen.configuration.model.as_deref(), Some(model));
        assert!(chosen.profile_id.is_none() && chosen.configuration.options.is_empty());
    }
    for model in ["provider/hidden", "provider/unknown"] {
        assert_eq!(
            explicit(host.root(), VIBE.into(), model.into())
                .await
                .unwrap_err(),
            "model_not_selectable"
        );
    }
    assert_eq!(
        explicit(host.root(), "antigravity".into(), "anything".into())
            .await
            .unwrap_err(),
        "unsupported_subagent_provider"
    );

    assert_eq!(
        explicit(host.root(), "codex".into(), "anything".into())
            .await
            .unwrap_err(),
        "provider_unavailable"
    );
    sqlx::query("INSERT INTO agents_disabled VALUES('mistral-vibe')")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        list(host.root(), json!({})).await.unwrap()["providers"],
        json!([])
    );
    assert_eq!(
        explicit(host.root(), VIBE.into(), "provider/valid".into())
            .await
            .unwrap_err(),
        "provider_disabled"
    );
}
