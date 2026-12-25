//! Real Host/HTTP + Git/SQLite/helper and real user-manager scope; only the app-server wire is a peer.
#[allow(dead_code)]
mod agent_toolkits_fixtures;
#[allow(dead_code)]
mod support;

use agent_toolkits_fixtures::Host;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reylo::sqlx::Connection as _;
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt};
use support::{Case, MISSION, git, id};

fn install(case: &Case) {
    let exe = case.0.join("codex");
    fs::write(
        &exe,
        format!(
            "#!{}\n{}",
            fs::read_link(case.0.join("python3")).unwrap().display(),
            include_str!("codemode_codex_continuity_fixtures/app-server.py")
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

fn events(case: &Case) -> Vec<Value> {
    fs::read_to_string(case.0.join("codex-events"))
        .unwrap()
        .lines()
        .map(|v| serde_json::from_str(v).unwrap())
        .collect()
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

const LITERAL: &str = "literal \"hello\" <again>?";

#[tokio::test]
async fn leader_resumes_offered_work_and_accepts_new_chat_after_restart() {
    let case = Case::new();
    case.repositories();
    install(&case);
    let mission = case.seed_mission();
    fs::write(case.0.join("mission-leader"), "").unwrap();
    let turns = format!("{MISSION}/turns");
    let conversation = format!("{MISSION}/conversation");
    let message = |text| {
        json!({
            "request_id":id(), "text":text,
            "selection":{"profile_id":null,"configuration":{"agent_id":"codex","model":"fixture-codex","options":{}}}
        })
    };
    let host = Host::start(&case).await;
    assert_eq!(
        host.post("/v1/agents/codex/probe", &Value::Null, 200).await["status"],
        "ready"
    );
    let first = host
        .post(&turns, &message("Read the Mission guidance."), 202)
        .await;
    wait_for_leader_turn(&host, &conversation, &first["turn_id"], "completed").await;
    host.stop().await;

    // Dismiss is local. The first send after restart is a normal chat request.
    let host = Host::start(&case).await;
    fs::write(case.0.join("stale-history"), "").unwrap();
    let before = events(&case).len();
    let new = host.post(&turns, &message("continue"), 202).await;
    wait_for_leader_turn(&host, &conversation, &new["turn_id"], "completed").await;
    assert_eq!(
        events(&case)[before..]
            .iter()
            .filter(|e| e["method"] == "turn/start")
            .count(),
        1
    );
    assert_eq!(events(&case).last().unwrap()["user"], "continue");
    fs::remove_file(case.0.join("stale-history")).unwrap();

    // The old prompt reached the provider and executed a tool before the
    // process lost its reply. Resume All must offer a new continuation.
    fs::write(case.0.join("lose-reply"), "").unwrap();
    let old = host.post(&turns, &message(LITERAL), 202).await;
    wait_for_leader_turn(&host, &conversation, &old["turn_id"], "failed").await;
    host.stop().await;
    fs::remove_file(case.0.join("lose-reply")).unwrap();
    let host = Host::start(&case).await;
    let before = events(&case).len();
    let decision = json!({"request_id":id(),"items":[{
        "scope":"leader","mission_id":mission["mission_id"],"attempt_id":old["turn_id"]
    }]});
    let receipt = host
        .post("/v1/workspace/recovery/resume-all", &decision, 200)
        .await;
    assert_eq!(receipt["results"][0]["outcome"], "resumed", "{receipt}");
    let completed = host
        .poll(&conversation, |value| {
            value["turns"]
                .as_array()
                .unwrap()
                .last()
                .is_some_and(|row| row["turn_id"] != old["turn_id"] && row["status"] == "completed")
        })
        .await;
    assert!(
        completed["turns"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| { row["turn_id"] == old["turn_id"] && row["status"] == "failed" })
    );
    assert_eq!(
        host.post("/v1/workspace/recovery/resume-all", &decision, 200)
            .await,
        receipt
    );
    let seen = events(&case);
    let offers = seen[before..]
        .iter()
        .filter(|e| e["method"] == "turn/start")
        .collect::<Vec<_>>();
    assert_eq!(offers.len(), 1, "{seen:?}");
    assert_ne!(offers[0]["user"], LITERAL);
    host.stop().await;
}

async fn wait_for_leader_turn(host: &Host, conversation: &str, id: &Value, status: &str) {
    host.poll(conversation, |snapshot| {
        snapshot["turns"]
            .as_array()
            .unwrap()
            .iter()
            .any(|turn| turn["turn_id"] == *id && turn["status"] == status)
    })
    .await;
}

#[tokio::test]
async fn denied_dynamic_and_mcp_tool_calls_allow_a_valid_followup() {
    let (case, host, route) = setup().await;
    fs::write(case.0.join("tool-typo"), "").unwrap();
    host.post(&route, &json!({"action":"message","text":LITERAL}), 202)
        .await;
    let state = host
        .poll(&route, |v| v["session"]["state"] != "running")
        .await;
    assert_eq!(state["session"]["state"], "discussing", "{state}");
    assert!(
        state["session"]["history"][1]
            .to_string()
            .contains("Read project guidance.")
    );
    host.stop().await;
}

#[tokio::test]
async fn restored_compacted_thread_gets_new_bridge_and_refreshed_context_without_history_replay() {
    let (case, host, route) = setup().await;
    let first = host.get(&route).await;
    let first = first["session"]["history"][0]["turn_id"].as_str().unwrap();
    let capture = host.get(&format!("/v1/conversation-context/{first}")).await;
    assert_eq!(capture["prepared_input"]["session_transition"], "started");
    assert_eq!(capture["prepared_input"]["instruction_delivery"], "native");
    assert_eq!(
        capture["prepared_input"]["usage"]["last"]["totalTokens"],
        6500
    );
    host.stop().await;
    let host = Host::start(&case).await;
    host.post(&route, &json!({"action":"message","text":LITERAL}), 202)
        .await;
    let state = host
        .poll(&route, |v| v["session"]["state"] != "running")
        .await;
    assert_eq!(state["session"]["state"], "discussing", "{state}");
    assert_eq!(state["session"]["history"][1]["user"], LITERAL);
    let last = state["session"]["history"][1]["turn_id"].as_str().unwrap();
    let capture = host.get(&format!("/v1/conversation-context/{last}")).await;
    let input = &capture["prepared_input"];
    assert_eq!(input["session_transition"], "continued");
    assert_eq!(input["instruction_delivery"], "native");
    assert!(
        input["host_instructions"]
            .as_str()
            .unwrap()
            .contains("sakti_codemode")
    );
    let messages = input["adapter_input"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    let refresh = messages[0]["text"].as_str().unwrap();
    assert!(refresh.starts_with("Changed Host turn context (data): "));
    assert!(refresh.contains("Current Code Mode catalog (replaces any earlier catalog):"));
    assert!(!refresh.contains("Completed Host exchanges (JSON): "));
    assert!(!refresh.contains("Project Onboarding agent"));
    assert_eq!(
        messages[1],
        json!({"type":"text","text":LITERAL,"text_elements":[]})
    );
    let ev = events(&case);
    assert_eq!(ev.len(), 4, "{ev:?}");
    assert_eq!(ev[0]["method"], "thread/start");
    assert_eq!(ev[2]["method"], "thread/resume");
    assert_eq!(ev[0]["thread"], ev[2]["thread"]);
    assert_ne!(ev[0]["bridge"], ev[2]["bridge"]);
    assert_eq!(ev[2]["prior_tools"], 1);
    host.stop().await;
}

#[tokio::test]
async fn rejected_checkpoint_offers_one_fresh_prompt_after_saved_rollout_drift() {
    let (case, host, route) = setup().await;
    host.post(&route, &json!({"action":"message","text":LITERAL}), 202)
        .await;
    let state = host
        .poll(&route, |v| v["session"]["state"] != "running")
        .await;
    assert_eq!(state["session"]["state"], "discussing", "{state}");
    host.stop().await;

    let mut db = reylo::sqlx::SqliteConnection::connect_with(
        &reylo::sqlx::sqlite::SqliteConnectOptions::new().filename(case.database()),
    )
    .await
    .unwrap();
    let changed = reylo::sqlx::query(
        "UPDATE project_onboarding SET document=json_set(document,'$.native_checkpoint.history','{}')
         WHERE json_type(document,'$.native_checkpoint')='object'",
    ).execute(&mut db).await.unwrap();
    assert_eq!(changed.rows_affected(), 1);
    drop(db);

    let host = Host::start(&case).await;
    assert_eq!(
        host.post("/v1/agents/codex/probe", &Value::Null, 200).await["status"],
        "ready"
    );
    let before = events(&case).len();
    host.post(&route, &json!({"action":"message","text":LITERAL}), 202)
        .await;
    let state = host
        .poll(&route, |v| v["session"]["state"] != "running")
        .await;
    // The saved checkpoint was dropped before launch: one fresh prompt, no resend.
    assert_eq!(state["session"]["state"], "discussing", "{state}");
    let last = state["session"]["history"]
        .as_array()
        .unwrap()
        .last()
        .unwrap();
    assert_eq!(last["user"], LITERAL);
    let last = last["turn_id"].as_str().unwrap();
    let capture = host.get(&format!("/v1/conversation-context/{last}")).await;
    let input = &capture["prepared_input"];
    assert_eq!(input["session_transition"], "replacement");
    assert_eq!(input["instruction_delivery"], "native");
    let messages = input["adapter_input"].as_array().unwrap();
    assert!(
        messages[0]["text"]
            .as_str()
            .unwrap()
            .starts_with("Completed Host exchanges (JSON): "),
        "{messages:?}"
    );
    assert_eq!(
        messages.last().unwrap(),
        &json!({"type":"text","text":LITERAL,"text_elements":[]})
    );
    let ev = events(&case);
    assert_eq!(ev.len(), before + 2, "{ev:?}");
    assert_eq!(ev[before]["method"], "thread/start", "{ev:?}");
    assert_eq!(ev[before + 1]["method"], "turn/start", "{ev:?}");
    assert_ne!(ev[0]["thread"], ev[before]["thread"]);
    host.stop().await;
}

#[tokio::test]
async fn rejected_resume_history_starts_one_replacement_before_offer() {
    let (case, host, route) = setup().await;
    fs::write(case.0.join("stale-history"), "").unwrap();
    let before = events(&case).len();
    host.post(&route, &json!({"action":"message","text":LITERAL}), 202)
        .await;
    let state = host
        .poll(&route, |v| v["session"]["state"] != "running")
        .await;
    assert_eq!(state["session"]["state"], "discussing", "{state}");
    let all = events(&case);
    assert_eq!(
        all[before..]
            .iter()
            .map(|event| event["method"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["thread/resume", "thread/start", "turn/start"]
    );
    assert_eq!(all[before + 2]["user"], LITERAL);
    assert_ne!(all[before]["thread"], all[before + 2]["thread"]);
    host.stop().await;
}

#[tokio::test]
async fn wrong_resumed_thread_does_not_issue_a_second_turn_or_start() {
    let (case, host, route) = setup().await;
    fs::write(case.0.join("wrong-thread"), "").unwrap();
    host.post(&route, &json!({"action":"message","text":LITERAL}), 202)
        .await;
    let state = host
        .poll(&route, |v| v["session"]["state"] != "running")
        .await;
    assert_eq!(state["session"]["state"], "failed");
    let ev = events(&case);
    assert_eq!(ev.len(), 3, "{ev:?}");
    assert_eq!(ev[2]["method"], "thread/resume");
    host.stop().await;
}

#[tokio::test]
async fn dispatched_loss_preserves_history_without_automatic_tool_replay() {
    let (case, host, route) = setup().await;
    fs::write(case.0.join("lose-reply"), "").unwrap();
    host.post(&route, &json!({"action":"message","text":LITERAL}), 202)
        .await;
    let state = host
        .poll(&route, |v| v["session"]["state"] != "running")
        .await;
    assert_eq!(state["session"]["state"], "failed");
    let before = events(&case);
    assert_eq!(before.len(), 4, "{before:?}");
    host.stop().await;
    let host = Host::start(&case).await;
    let _ = host.get("/v1/workspace/recovery").await;
    assert_eq!(events(&case), before);
    host.stop().await;
}

#[tokio::test]
async fn stale_a_after_model_b_is_a_bounded_replacement_not_a_reopen() {
    let (case, host, route) = setup().await;
    for (model, text) in [
        ("fixture-codex-b", "switch B"),
        ("fixture-codex", "return A"),
    ] {
        let selection = json!({"profile_id":null,"configuration":{"agent_id":"codex","model":model,"options":{}}});
        host.post(
            &route,
            &json!({"action":"message","text":text,"selection":selection}),
            202,
        )
        .await;
        let state = host
            .poll(&route, |v| v["session"]["state"] != "running")
            .await;
        assert_eq!(state["session"]["state"], "discussing", "{state}");
        let op = state["session"]["history"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["turn_id"]
            .as_str()
            .unwrap();
        let context = host.get(&format!("/v1/conversation-context/{op}")).await;
        assert_eq!(
            context["prepared_input"]["session_transition"],
            "replacement"
        );
        assert_eq!(context["prepared_input"]["effective_model"], model);
    }
    let ev = events(&case);
    assert_eq!(ev.len(), 6);
    for i in [0, 2, 4] {
        assert_eq!(ev[i]["method"], "thread/start");
    }
    assert_ne!(ev[0]["thread"], ev[4]["thread"]);
    host.stop().await;
}

#[tokio::test]
async fn account_mismatch_is_blocked_before_start_or_resume() {
    let (case, host, route) = setup().await;
    let before = events(&case);
    fs::write(case.0.join("wrong-account"), "").unwrap();
    host.post(&route, &json!({"action":"message","text":LITERAL}), 202)
        .await;
    let state = host
        .poll(&route, |v| v["session"]["state"] != "running")
        .await;
    assert_eq!(state["session"]["state"], "failed");
    assert_eq!(events(&case), before);
    host.stop().await;
}
