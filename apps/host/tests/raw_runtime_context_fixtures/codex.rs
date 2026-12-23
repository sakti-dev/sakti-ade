use crate::agent_toolkits_fixtures::Host;
use crate::support::{Case, git, id};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt};

fn install(case: &Case) {
    let exe = case.0.join("codex");
    fs::write(
        &exe,
        format!(
            "#!{}\n{}",
            fs::read_link(case.0.join("python3")).unwrap().display(),
            include_str!("../codemode_codex_continuity_fixtures/app-server.py")
        ),
    )
    .unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
    let token = format!("fixture.{}.fixture", URL_SAFE_NO_PAD.encode(serde_json::to_vec(
        &json!({"exp":4102444800_i64,"https://api.openai.com/auth":{"chatgpt_account_id":"ws","chatgpt_user_id":"usr"}})).unwrap()));
    let dir = case.0.join(".codex");
    fs::create_dir(&dir).unwrap();
    let auth = dir.join("auth.json");
    fs::write(&auth, json!({"auth_mode":"chatgpt","tokens":{"account_id":"ws","access_token":token,"id_token":token}}).to_string()).unwrap();
    fs::set_permissions(auth, fs::Permissions::from_mode(0o600)).unwrap();
    let repo = case.0.join("API");
    fs::write(repo.join("AGENTS.md"), "continuity marker\n").unwrap();
    git(&repo, &["add", "AGENTS.md"]);
    git(&repo, &["commit", "-m", "Guidance"]);
}

async fn setup() -> (Case, Host, String) {
    let case = Case::new();
    case.repositories();
    install(&case);
    let host = Host::start(&case).await;
    assert_eq!(
        host.post("/v1/agents/codex/probe", &Value::Null, 200).await["status"],
        "ready"
    );
    let revision = host.get("/v1/agent-preferences").await["revision"].clone();
    host.request(reqwest::Method::PUT,"/v1/agent-preferences",&json!({"request_id":id(),"expected_revision":revision,
        "pinned_agent_ids":[],"default_selection":{"profile_id":null,"configuration":{"agent_id":"codex","model":"fixture-codex","options":{}}}}),200).await;
    let project = host
        .post("/v1/projects", &json!({"path":case.0.join("API")}), 201)
        .await;
    let route = format!(
        "/v1/projects/{}/onboarding",
        project["project_id"].as_str().unwrap()
    );
    host.post(&route, &json!({"action":"prepare"}), 202).await;
    let state = host
        .poll(&route, |v| v["session"]["state"] != "running")
        .await;
    assert_eq!(state["session"]["state"], "discussing", "{state}");
    (case, host, route)
}

#[tokio::test]
async fn actual_codex_wire() {
    let (case, host, route) = setup().await;
    let state = host.get(&route).await;
    let op = state["session"]["history"][0]["turn_id"].as_str().unwrap();
    let page = super::read_page(&host, op).await;
    super::assert_wire(&page, "codex");
    let nested = page["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["channel"] == "codemode" && e["kind"] == "tool_result")
        .unwrap();
    let mut db = crate::db::connect_sqlite(&case.database(), crate::db::Policy::Observation)
        .await
        .unwrap();
    let preview: String = reylo::sqlx::query_scalar(
        "SELECT detail_preview FROM conversation_tool_calls WHERE turn_id=? AND parent_script_id=?",
    )
    .bind(op)
    .bind(nested["script_id"].as_str().unwrap())
    .fetch_one(&mut db)
    .await
    .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&preview).unwrap(),
        nested["payload"]
    );
    assert!(preview.contains("continuity marker"));
    host.stop().await;
}

#[tokio::test]
async fn interrupted_after_tool_reply_has_gap_not_turn_end() {
    let (case, host, route) = setup().await;
    fs::write(case.0.join("lose-reply"), "").unwrap();
    host.post(
        &route,
        &json!({"action":"message","text":"literal \"hello\" <again>?"}),
        202,
    )
    .await;
    host.poll(&route, |v| v["session"]["state"] != "running")
        .await;
    let mut db = crate::db::connect_sqlite(&case.database(), crate::db::Policy::Observation)
        .await
        .unwrap();
    let op = super::latest_context_operation(&mut db).await;
    let page = host
        .poll(&format!("/v1/conversation-context/{op}/raw"), |v| {
            v["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["kind"] == "capture_gap")
        })
        .await;
    let events = page["events"].as_array().unwrap();
    assert!(
        events
            .iter()
            .any(|e| e["channel"] == "codemode" && e["kind"] == "tool_result"),
        "raw capture: {page}\npeer events: {}",
        fs::read_to_string(case.0.join("codex-events")).unwrap_or_default()
    );
    assert!(events.iter().all(|e| e["kind"] != "turn_end"));
    host.stop().await;
}
