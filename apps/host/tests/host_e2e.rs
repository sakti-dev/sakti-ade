//! Joined acceptance: run the ordinary, unmodified binary under the production policy.
mod support;

use reqwest::Method;
use serde_json::{Value, json};
use std::{fs, os::unix::fs::MetadataExt, path::Path};
use support::{Case, EXPLORATION, Host, MISSION, exact_selection, fixture, git, id, live, turn};

const PROBE: &str = "/v1/agents/mistral-vibe/probe";

#[tokio::test]
async fn disabled_runtime_blocks_new_plan_turns_across_host_restart() {
    let case = Case::new();
    let host = case.start().await;
    assert_eq!(
        host.request(Method::POST, PROBE, String::new(), 200).await["status"],
        "ready"
    );
    let path = "/v1/agent-preferences";
    let mut change = json!({
        "request_id": id(),
        "expected_revision": 0,
        "default_selection": null,
        "pinned_agent_ids": [],
        "runtime_enablement": {"agent_id":"mistral-vibe", "enabled":false},
    });
    let saved = host
        .request(Method::PUT, path, change.to_string(), 200)
        .await;
    assert_eq!(saved["disabled_agent_ids"], json!(["mistral-vibe"]));
    assert_eq!(
        host.request(Method::PUT, path, change.to_string(), 200)
            .await,
        saved
    );
    host.stop().await;

    let host = case.start().await;
    assert_eq!(host.get(path).await, saved);
    assert_eq!(
        vibe(&host.get("/v1/agents").await)["availability"],
        "unavailable"
    );
    for explicit in [Value::Null, exact_selection()] {
        let request = json!({"request_id":id(), "text":"Hello", "agent_selection":explicit});
        assert_eq!(
            host.post("/v1/plan/turns", &request, 422).await["code"],
            "agent_selection_unavailable"
        );
    }
    assert!(case.prompts().is_empty());
    change["request_id"] = json!(id());
    change["expected_revision"] = saved["revision"].clone();
    change["runtime_enablement"]["enabled"] = json!(true);
    host.request(Method::PUT, path, change.to_string(), 200)
        .await;
    assert_eq!(host.plan("Hello").await["status"], "completed");
    assert_eq!(case.prompts().len(), 1);
    host.stop().await;
}

#[tokio::test]
async fn plan_dispatches_and_replays_the_explicit_agent_selection() {
    let case = Case::new();
    let host = case.start().await;
    assert_eq!(
        host.request(Method::POST, PROBE, String::new(), 200).await["status"],
        "ready"
    );
    let path = "/v1/plan/turns";
    let mut request = json!({
        "request_id": id(),
        "text": "Remember the current selection",
        "agent_selection": exact_selection()
    });
    request["agent_selection"]["configuration"]["model"] = json!("missing-model");
    assert_eq!(
        host.post(path, &request, 422).await["code"],
        "agent_selection_unavailable"
    );
    assert!(case.prompts().is_empty());
    request["agent_selection"] = exact_selection();
    let accepted = host.post(path, &request, 202).await;
    assert_eq!(accepted["agent_selection"], exact_selection());
    let snapshot = host
        .poll("/v1/plan", |plan| plan["turns"][0]["status"] == "completed")
        .await;
    assert_eq!(snapshot["turns"][0]["agent_selection"], exact_selection());
    let calls = case.prompts();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0]["settings"],
        json!({"model":"large","reasoning_effort":"high"})
    );
    host.stop().await;

    let host = case.start().await;
    assert_eq!(host.post(path, &request, 200).await, snapshot["turns"][0]);
    request.as_object_mut().unwrap().remove("agent_selection");
    assert_eq!(
        host.post(path, &request, 409).await["code"],
        "request_id_conflict"
    );
    assert_eq!(case.prompts().len(), 1);
    let preferences = host
        .request(
            Method::PUT,
            "/v1/agent-preferences",
            json!({
                "request_id": id(),
                "expected_revision": 0,
                "default_selection": exact_selection(),
                "pinned_agent_ids": [],
            })
            .to_string(),
            200,
        )
        .await;
    assert_eq!(preferences["default_selection"], exact_selection());
    let turn = host.plan("Use the default agent from Settings").await;
    assert_eq!(turn["status"], "completed");
    assert!(turn.get("agent_selection").is_none());
    let calls = case.prompts();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1]["settings"], calls[0]["settings"]);
    host.stop().await;
}

fn vibe(catalog: &Value) -> &Value {
    catalog["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["agent_id"] == "mistral-vibe")
        .unwrap()
}

#[tokio::test]
async fn default_and_adapter_readiness_configured_vibe_is_available_before_any_catalog_read() {
    let case = Case::new();
    let host = case.start().await;
    let before = case.events();
    let catalog = host.get("/v1/agents").await;
    assert_eq!(vibe(&catalog)["availability"], "available", "{catalog}");
    assert_eq!(catalog, host.get("/v1/agents").await);
    assert_eq!(case.events(), before);
    assert!(case.prompts().is_empty());
    assert!(
        !case
            .0
            .join("data/harnesses/mistral-vibe/active.json")
            .exists()
    );
    assert_eq!(host.plan("A plain greeting").await["status"], "completed");
    assert_eq!(case.prompts().len(), 1);
    host.stop().await;
}

#[tokio::test]
async fn default_and_adapter_readiness_auth_and_unsupported_policy_send_no_prompts() {
    let case = Case::new();
    fs::write(case.0.join("require-auth"), "").unwrap();
    let host = case.start().await;
    for (sample, availability) in [
        ("auth-required", "unavailable"),
        ("policy-unsupported", "unsupported"),
    ] {
        let expected = fixture(&format!("adapters/{sample}"));
        let probe = host.request(Method::POST, PROBE, String::new(), 200).await;
        assert_eq!(probe["status"], expected["status"], "{probe}");
        assert_eq!(probe["catalog"], Value::Null);
        assert_eq!(
            probe["sign_in_hint"].is_null(),
            expected["sign_in_hint"].is_null()
        );
        assert_eq!(
            vibe(&host.get("/v1/agents").await)["availability"],
            availability
        );
        assert_eq!(host.plan(sample).await["status"], "failed");
        assert!(case.prompts().is_empty());
        if sample == "auth-required" {
            fs::remove_file(case.0.join("require-auth")).unwrap();
            fs::create_dir(case.0.join("data/vibe-home/hooks")).unwrap();
        }
    }
    host.stop().await;
}

#[tokio::test]
async fn default_and_adapter_readiness_wrong_version_and_post_dispatch_failure_never_replay() {
    let case = Case::new();
    fs::write(case.0.join("incompatible"), "").unwrap();
    let host = case.start().await;
    let probe = host.request(Method::POST, PROBE, String::new(), 200).await;
    assert_eq!(probe["status"], "incompatible");
    assert!(case.prompts().is_empty());
    fs::remove_file(case.0.join("incompatible")).unwrap();
    assert_eq!(
        host.request(Method::POST, PROBE, String::new(), 200).await["status"],
        "ready"
    );
    let turn = host.plan("exit-after-chunk").await;
    assert_eq!(turn["status"], "failed");
    assert_eq!(turn["error_code"], "harness_failed");
    assert!(!turn["assistant_text"].as_str().unwrap().is_empty());
    host.post(
        "/v1/plan/turns",
        &json!({
            "request_id": turn["request_id"], "text": "exit-after-chunk"
        }),
        200,
    )
    .await;
    assert_eq!(case.prompts().len(), 1);
    host.stop().await;
}

#[tokio::test]
async fn worker_capability_catalog_reports_managed_installation_without_dispatch() {
    let case = Case::new();
    let host = case.start().await;
    let catalog = host.get("/v1/worker-runtime-capabilities").await;
    let providers = catalog["providers"].as_array().unwrap();
    assert_eq!(
        providers
            .iter()
            .map(|row| row["agent_id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["codex", "mistral-vibe", "pi"]
    );
    assert!(
        providers
            .iter()
            .all(|row| { row["ready"] == false && row["blocker"] == "runtime_unavailable" }),
        "{catalog}"
    );
    assert_eq!(host.get("/v1/worker-runtime-capabilities").await, catalog);
    host.stop().await;
    assert!(case.prompts().is_empty());
}

#[tokio::test]
async fn restart_keeps_mission_history_and_excludes_a_second_host() {
    let case = Case::new();
    let mission = case.seed_mission();
    for _ in 0..2 {
        let host = case.start().await;
        case.rejects("Could not exclusively lock Host data directory")
            .await;
        let snapshot = host.get("/v1/plan").await;
        assert_eq!(snapshot["turns"][0]["assistant_text"], "Legacy findings");
        assert_eq!(snapshot["turns"][0]["exploration_id"], EXPLORATION);
        let detail = host.get(&format!("/v1/explorations/{EXPLORATION}")).await;
        assert_eq!(detail["findings_text"], "Legacy findings");
        assert_eq!(detail["project_scope"].as_array().unwrap().len(), 2);
        assert_eq!(
            host.get("/v1/agent-profiles").await["profiles"][0]["name"],
            "Legacy profile"
        );
        assert_eq!(host.get(MISSION).await, mission);
        let conversation = host.get(&format!("{MISSION}/conversation")).await;
        let history = conversation["turns"].as_array().unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0]["turn_id"], mission["conversation_id"]);
        assert_eq!(history[0]["origin"], "approval");
        assert_eq!(history[0]["assistant_text"], "Legacy Leader reply");
        host.stop().await;
        assert!(case.prompts().is_empty());
    }
}

async fn running(host: &Host, text: &str) -> Value {
    let request = turn(text);
    let path = format!("{MISSION}/turns");
    host.post(&path, &request, 202).await;
    // The submit connection is gone. Observe the committed delta from a new connection.
    let transcript = host
        .poll(&format!("{MISSION}/conversation"), |v| {
            v["turns"].as_array().unwrap().last().is_some_and(|t| {
                t["request_id"] == request["request_id"]
                    && t["status"] == "running"
                    && t["assistant_text"] == format!("Partial {text}")
            })
        })
        .await;
    let last = transcript["turns"].as_array().unwrap().last().unwrap();
    assert_eq!(host.post(&path, &request, 200).await, *last);
    last.clone()
}

#[tokio::test]
async fn specify_restart_and_cancellation_retains_partial_and_only_completed_history() {
    let case = Case::new();
    case.seed_with_checkouts(false);
    let host = case.start().await;
    let path = format!("{MISSION}/turns");
    let conversation = format!("{MISSION}/conversation");
    let completed = turn("follow:prior");
    host.post(&path, &completed, 202).await;
    host.poll(&conversation, |v| v["turns"][1]["status"] == "completed")
        .await;
    let mut interrupted = running(&host, "hold:crash").await;
    host.crash().await;

    let host = case.start().await;
    interrupted["status"] = json!("interrupted");
    interrupted["error_code"] = json!("host_interrupted");
    assert_eq!(host.get(&conversation).await["turns"][2], interrupted);
    assert_eq!(case.messages("hold:crash").len(), 1);

    let active = running(&host, "hold:cancel").await;
    let peer = case.messages("hold:cancel")[0]["pid"].as_i64().unwrap();
    let cancel_path = format!("{path}/cancel");
    let mut cancel = fixture("specify/cancel");
    cancel["expected_turn_id"] = interrupted["turn_id"].clone();
    assert_eq!(
        host.post(&cancel_path, &cancel, 409).await["code"],
        "turn_conflict"
    );
    assert!(live(peer));
    assert_eq!(
        host.post(&path, &turn("while busy"), 409).await["code"],
        "conversation_busy"
    );
    cancel["request_id"] = json!(id());
    cancel["expected_turn_id"] = active["turn_id"].clone();
    let cancelled = host.post(&cancel_path, &cancel, 200).await;
    assert!(!live(peer), "cancel returned before child cleanup");
    assert_eq!(cancelled["status"], "cancelled");
    assert_eq!(cancelled["assistant_text"], "Partial hold:cancel");
    assert_eq!(cancelled["error_code"], "user_cancelled");
    assert_eq!(host.post(&cancel_path, &cancel, 200).await, cancelled);

    let next = turn("follow:next");
    host.post(&path, &next, 202).await;
    let snapshot = host
        .poll(&conversation, |v| v["turns"][4]["status"] == "completed")
        .await;
    assert_eq!(snapshot["turns"].as_array().unwrap().len(), 5);
    assert_eq!(
        snapshot["turns"][4]["assistant_text"],
        "Complete follow:next"
    );
    let prompts = case.messages("follow:next");
    assert_eq!(prompts.len(), 1);
    let payload = &prompts[0]["params"]["prompt"];
    let history: Value = serde_json::from_str(
        payload[1]["text"]
            .as_str()
            .unwrap()
            .strip_prefix("Completed Host exchanges (JSON): ")
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        history,
        json!([
            {"user":snapshot["turns"][0]["user_text"], "assistant":"Legacy Leader reply"},
            {"user":"follow:prior", "assistant":"Complete follow:prior"}
        ])
    );
    assert!(!payload.to_string().contains("hold:"));
    host.stop().await;
    assert_eq!(case.messages("hold:crash").len(), 1);
}

#[tokio::test]
async fn shutdown_and_limits_real_router_rejects_bad_input_and_reaps_active_peer() {
    let case = Case::new();
    case.seed_with_checkouts(false);
    let host = case.start().await;
    for (path, limit) in [
        (PROBE.to_owned(), 8192),
        (format!("{MISSION}/turns"), 65536),
        (format!("{MISSION}/build"), 65536),
    ] {
        for (body, code, expected) in [
            ("{".into(), 400, "invalid_request"),
            ("x".repeat(limit + 1), 413, "request_too_large"),
        ] {
            let reply = host.request(Method::POST, &path, body, code).await;
            assert_eq!(reply, json!({"code":expected}));
        }
    }
    let turns = format!("{MISSION}/turns");
    host.post(&turns, &turn(&"x".repeat(8193)), 413).await;
    assert!(case.prompts().is_empty());
    running(&host, "hold:shutdown").await;
    let peer = case.messages("hold:shutdown")[0]["pid"].as_i64().unwrap();
    assert!(live(peer));
    host.stop().await;
    assert!(!live(peer));
    let host = case.start().await;
    let transcript = host.get(&format!("{MISSION}/conversation")).await;
    assert_eq!(transcript["turns"][1]["status"], "interrupted");
    assert_eq!(
        transcript["turns"][1]["assistant_text"],
        "Partial hold:shutdown"
    );
    host.stop().await;
}

#[tokio::test]
async fn default_and_adapter_readiness_plan_proposal_and_exact_leader_options() {
    let case = Case::new();
    case.repositories();
    let host = case.start().await;
    for repo in ["API", "Desktop"] {
        host.post("/v1/projects", &json!({"path":case.0.join(repo)}), 201)
            .await;
    }
    let turn = host
        .plan("Implement the shared change in API and Desktop")
        .await;
    assert_eq!(turn["status"], "completed");
    let path = format!(
        "/v1/mission-proposals?origin_request_id={}",
        turn["request_id"].as_str().unwrap()
    );
    let proposed = host
        .poll(&path, |v| v["proposals"].as_array().unwrap().len() == 1)
        .await;
    let draft = &proposed["proposals"][0];
    assert_eq!(draft["projects"].as_array().unwrap().len(), 2);
    let url = format!(
        "/v1/mission-proposals/{}/approval",
        draft["proposal_id"].as_str().unwrap()
    );
    let mut review = fixture("mission/approve");
    review["leader_selection"] = exact_selection();
    review["permission_mode"] = json!("full_access");
    let approval = host.post(&url, &review, 201).await;
    let mid = &approval["mission"]["mission_id"];
    assert_eq!(
        host.post(&url, &review, 200).await["mission"]["mission_id"],
        *mid
    );
    let path = format!("/v1/missions/{}", mid.as_str().unwrap());
    let mission = host
        .poll(&path, |m| m["leader_attempt"]["status"] == "completed")
        .await;
    assert_eq!(mission["leader_selection"], exact_selection());
    assert_eq!(mission["permission_mode"], "full_access");
    let pick = json!({"permission_mode":"accept_edits"});
    assert_eq!(
        host.request(
            Method::PUT,
            &format!("{path}/permission-mode"),
            pick.to_string(),
            200
        )
        .await,
        pick,
    );
    assert_eq!(host.get(&path).await["permission_mode"], "accept_edits");
    assert_eq!(
        host.post(&url, &review, 200).await["mission"]["mission_id"],
        *mid
    );
    assert_eq!(host.get(&path).await["permission_mode"], "accept_edits");
    review["permission_mode"] = json!("ask_for_approval");
    host.post(&url, &review, 409).await;
    let calls = case.prompts();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(calls[0]["settings"]["model"], "small");
    assert_eq!(
        calls[1]["settings"],
        json!({"model":"large","reasoning_effort":"high"})
    );
    host.stop().await;
}

#[tokio::test]
async fn approving_explore_evidence_keeps_the_reviewed_attempt_after_restart() {
    use reylo::sqlx::{self, Connection as _, sqlite::SqliteConnectOptions};

    let case = Case::new();
    case.repositories();
    let host = case.start().await;
    for repo in ["API", "Desktop"] {
        host.post("/v1/projects", &json!({"path":case.0.join(repo)}), 201)
            .await;
    }
    let turn = host
        .plan("Implement the shared change in API and Desktop")
        .await;
    let origin = turn["request_id"].as_str().unwrap();
    let proposals = format!("/v1/mission-proposals?origin_request_id={origin}");
    let result = host
        .poll(&proposals, |v| {
            v["proposals"].as_array().unwrap().len() == 1
        })
        .await;
    let draft = &result["proposals"][0];
    let project = draft["projects"][0]["project_id"].as_str().unwrap();
    let worker = id();
    let first = id();
    let newer = id();
    let mut db = sqlx::SqliteConnection::connect_with(
        &SqliteConnectOptions::new().filename(case.database()),
    )
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO subagent_runs(id,parent_scope,parent_id,preset,arguments,title,task,status,started_ms)
         VALUES (?,'plan',?,'explore','{}','Trace entry points','Inspect the API','completed',1)",
    ).bind(&worker).bind(origin).execute(&mut db).await.unwrap();
    sqlx::query(
        "INSERT INTO subagent_assignments(child_id,current_attempt,parent_conversation,parent_stamp,assignment_stamp,policy_stamp,selection_json,mounts)
         VALUES (?,?,'captain','','','','{}',?)",
    ).bind(&worker).bind(&first).bind(json!([{"project_id":project}]).to_string())
        .execute(&mut db).await.unwrap();
    for attempt in [&first, &newer] {
        sqlx::query(
            "INSERT INTO subagent_attempts(attempt_id,child_id,state,final_report)
             VALUES (?,?,'completed','Evidence for the report')",
        )
        .bind(attempt)
        .bind(&worker)
        .execute(&mut db)
        .await
        .unwrap();
    }
    let proposal_url = format!(
        "/v1/mission-proposals/{}",
        draft["proposal_id"].as_str().unwrap()
    );
    let mut brief = draft["brief"].clone();
    brief["explore_worker_ids"] = json!([worker]);
    let projects = draft["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            json!({
                "project_id":p["project_id"], "base_branch":p["base_branch"],
            })
        })
        .collect::<Vec<_>>();
    let rev = json!({"request_id":id(),"expected_revision":1,"input":{
        "brief":brief, "projects":projects,"leader_selection":null,
    }});
    let mut out_of_scope = rev.clone();
    out_of_scope["request_id"] = json!(id());
    out_of_scope["input"]["projects"] = json!([projects
        .iter()
        .find(|p| p["project_id"] != project)
        .unwrap()]);
    assert_eq!(
        host.request(Method::PUT, &proposal_url, out_of_scope.to_string(), 422)
            .await["code"],
        "explore_report_unavailable",
    );
    let updated = host
        .request(Method::PUT, &proposal_url, rev.to_string(), 200)
        .await;
    assert_eq!(updated["brief"]["explore_worker_ids"], json!([worker]));
    sqlx::query("UPDATE subagent_assignments SET current_attempt=? WHERE child_id=?")
        .bind(&newer)
        .bind(&worker)
        .execute(&mut db)
        .await
        .unwrap();
    db.close().await.unwrap();
    let mut review = fixture("mission/approve");
    review["revision"] = updated["revision"].clone();
    review["leader_selection"] = exact_selection();
    let response = host
        .post(&format!("{proposal_url}/approval"), &review, 201)
        .await;
    let mission = response["mission"]["mission_id"].as_str().unwrap();
    host.stop().await;
    let host = case.start().await;
    let attached = host
        .post(
            &format!("/v1/missions/{mission}/explore-reports"),
            &json!({"worker_id":worker}),
            200,
        )
        .await;
    assert_eq!(attached["attempt_id"], first);
    host.stop().await;
}

#[tokio::test]
async fn captain_permission_preference_survives_restart() {
    let case = Case::new();
    let host = case.start().await;
    let route = "/v1/plan/permission-mode";
    assert_eq!(host.get(route).await["permission_mode"], "accept_edits");
    let pick = json!({"permission_mode":"ask_for_approval"});
    assert_eq!(
        host.request(Method::PUT, route, pick.to_string(), 200)
            .await,
        pick
    );
    host.stop().await;
    let restarted = case.start().await;
    assert_eq!(restarted.get(route).await, pick);
    restarted.stop().await;
}

#[tokio::test]
async fn default_and_adapter_readiness_rejects_silently_ignored_options_before_dispatch() {
    let case = Case::new();
    case.seed_with_checkouts(false);
    fs::write(case.0.join("ignore-options"), "").unwrap();
    let host = case.start().await;
    let mut q = turn("follow:exact");
    q["selection"] = exact_selection();
    let path = format!("{MISSION}/turns");
    host.post(&path, &q, 202).await;
    let conversation = format!("{MISSION}/conversation");
    let transcript = host
        .poll(&conversation, |t| t["turns"][1]["status"] == "failed")
        .await;
    assert_eq!(
        transcript["turns"][1]["error_code"],
        "unsupported_configuration"
    );
    assert!(case.prompts().is_empty());
    fs::remove_file(case.0.join("ignore-options")).unwrap();
    let accepted = host.post(&path, &turn("follow:restored"), 202).await;
    assert_eq!(accepted["selection"], exact_selection());
    host.poll(&conversation, |t| t["turns"][2]["status"] == "completed")
        .await;
    let sent = case.messages("follow:restored");
    assert_eq!(
        sent[0]["settings"],
        json!({"model":"large", "reasoning_effort":"high"})
    );
    host.stop().await;
}

fn save_request(revision: u32) -> Value {
    let mut q = fixture("specify/save-spec");
    q["request_id"] = json!(id());
    q["expected_revision"] = json!(revision);
    q["content"]["projects"] = json!([
        {"project_id":"33333333-3333-4333-8333-333333333333", "markdown":"API only\n"},
        {"project_id":"44444444-4444-4444-8444-444444444444", "markdown":"Desktop only\n"}
    ]);
    q
}

async fn save(host: &Host, request: &Value, code: u16) -> Value {
    host.request(
        Method::PUT,
        &format!("{MISSION}/specification"),
        request.to_string(),
        code,
    )
    .await
}

async fn approved(host: &Host) -> (Value, Value, Value) {
    let request = save_request(0);
    let revision = save(host, &request, 201).await;
    assert_eq!(revision["revision"], 1);
    let approval = fixture("specify/approve-spec");
    assert_eq!(
        host.post(&format!("{MISSION}/specification/approval"), &approval, 200)
            .await,
        revision
    );
    let preview = host.get(&format!("{MISSION}/build-preview")).await;
    assert_eq!(preview["specification"], revision);
    let mut authorize = fixture("build/approve");
    authorize["projects"] = preview["projects"].clone();
    (request, revision, authorize)
}

#[tokio::test]
async fn specification_and_authorization_race_new_revision_wins_during_real_git_validation() {
    let case = Case::new();
    case.repositories();
    case.seed_mission();
    let host = case.start().await;
    let (saved, revision, authorize) = approved(&host).await;
    let path = format!("{MISSION}/build");
    let spec = format!("{MISSION}/specification");
    case.hold("validation");
    let edit = async {
        case.reached("validation").await;
        let mut update = save_request(1);
        update["content"]["markdown"] = json!("Revised after review.");
        let current = save(&host, &update, 201).await;
        case.release("validation");
        current
    };
    let (error, current) = tokio::join!(host.post(&path, &authorize, 422), edit);
    assert_eq!(error["code"], "specification_not_approved");
    assert_eq!(current["revision"], 2);
    let state = host.get(&spec).await;
    assert_eq!(state["current"], current);
    assert_eq!(state["approved_revision"], 1);
    assert_eq!(host.get(&format!("{spec}/revisions/1")).await, revision);
    assert_eq!(save(&host, &saved, 200).await, revision);
    let historical = host
        .post(
            &format!("{spec}/approval"),
            &fixture("specify/approve-spec"),
            200,
        )
        .await;
    assert_eq!(historical, revision);
    assert_eq!(host.get(&spec).await, state);
    assert_eq!(
        host.request(Method::GET, &path, String::new(), 404).await["code"],
        "build_not_found"
    );
    assert!(!case.worktrees().exists());
    host.stop().await;
}

#[tokio::test]
async fn two_project_build_recovery_conflict_single_authorization_and_pinned_retry() {
    let case = Case::new();
    case.repositories();
    case.seed(true);
    let host = case.start().await;
    let (saved, revision, authorize) = approved(&host).await;
    let path = format!("{MISSION}/build");
    let api = case.0.join("API");
    let desktop = case.0.join("Desktop");
    git(
        &api,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "base moved before approval",
        ],
    );
    let mut changed = authorize.clone();
    let member = changed["projects"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|p| p["project_id"] == "33333333-3333-4333-8333-333333333333")
        .unwrap();
    member["base_commit"] = json!(git(&api, &["rev-parse", "HEAD"]));
    let conflict = host.post(&path, &changed, 409).await;
    assert_eq!(conflict["code"], fixture("build/base-changed")["code"]);
    assert_eq!(conflict["preview"]["projects"], authorize["projects"]);
    assert!(!case.worktrees().exists());
    assert!(!case.0.join("created").exists());
    for root in [&api, &desktop] {
        assert!(git(root, &["branch", "--list", "sakti/*"]).is_empty());
    }
    case.hold("worktree");
    let ((a, first), (b, second)) = tokio::join!(
        host.response(Method::POST, &path, authorize.to_string()),
        host.response(Method::POST, &path, authorize.to_string())
    );
    assert!(
        matches!((a, b), (200, 202) | (202, 200)),
        "{a} {first} / {b} {second}"
    );
    let bid = &first["build_id"];
    assert_eq!(second["build_id"], *bid);
    case.reached("worktree").await;
    let tree = case
        .worktrees()
        .join(first["projects"][0]["project_id"].as_str().unwrap());
    let inode = fs::metadata(&tree).unwrap().ino();
    assert!(tree.join(".git").is_file());
    assert_eq!(fs::read_dir(case.worktrees()).unwrap().count(), 1);
    assert_eq!(host.get(MISSION).await["phase"], "build");
    assert_eq!(host.get(&path).await["projects"][0]["status"], "creating");
    let pick = json!({"permission_mode":"ask_for_approval"});
    assert_eq!(
        host.request(
            Method::PUT,
            &format!("{MISSION}/permission-mode"),
            pick.to_string(),
            200
        )
        .await,
        pick,
    );
    host.crash().await;
    case.release("worktree");

    // The worktree exists but Git's caller never acknowledged the creation.
    // Move the other branch again: retry must honor the authorized commits.
    git(
        &desktop,
        &["commit", "-q", "--allow-empty", "-m", "after approval"],
    );
    let host = case.start().await;
    let interrupted = host.get(&path).await;
    assert_eq!(interrupted["build_id"], *bid);
    assert_eq!(interrupted["status"], "interrupted");
    assert_eq!(interrupted["error_code"], "host_interrupted");
    assert_eq!(host.post(&path, &authorize, 200).await, interrupted);
    assert_eq!(host.get(MISSION).await["phase"], "build");
    assert_eq!(
        host.get(MISSION).await["permission_mode"],
        "ask_for_approval"
    );
    assert_eq!(save(&host, &saved, 200).await, revision);
    assert_eq!(
        save(&host, &save_request(1), 409).await["code"],
        "mission_not_in_specify"
    );
    let conversation = host.get(&format!("{MISSION}/conversation")).await;
    assert_eq!(conversation["can_message_leader"], true);
    assert_retry_blocked(&host).await;
    let mut retry = fixture("build/retry");
    retry["request_id"] = json!(id());
    retry["expected_build_id"] = bid.clone();
    let retry_path = format!("{path}/retry");
    assert_eq!(host.post(&retry_path, &retry, 202).await["build_id"], *bid);
    assert_eq!(host.post(&retry_path, &retry, 200).await["build_id"], *bid);
    let ready = host.poll(&path, |b| b["status"] != "preparing").await;
    assert_eq!(ready["status"], "ready", "{ready}");
    assert_eq!(ready["specification_revision"], 1);
    let pick = json!({"permission_mode":"accept_edits"});
    assert_eq!(
        host.request(
            Method::PUT,
            &format!("{MISSION}/permission-mode"),
            pick.to_string(),
            200
        )
        .await,
        pick,
    );
    assert_eq!(host.get(MISSION).await["permission_mode"], "accept_edits");
    assert_eq!(ready["projects"].as_array().unwrap().len(), 2);
    assert_eq!(fs::metadata(&tree).unwrap().ino(), inode);
    let created = fs::read_to_string(case.0.join("created")).unwrap();
    assert_eq!(created.lines().count(), 2);
    for (i, root) in [&api, &desktop].into_iter().enumerate() {
        let member = &ready["projects"][i];
        let pin = &authorize["projects"][i];
        assert_eq!(member["status"], "ready");
        assert_eq!(member["base_commit"], pin["base_commit"]);
        let worktree = Path::new(member["path"].as_str().unwrap());
        assert_eq!(
            worktree,
            case.worktrees().join(pin["project_id"].as_str().unwrap())
        );
        assert_eq!(
            git(worktree, &["rev-parse", "HEAD"]),
            pin["base_commit"].as_str().unwrap()
        );
        assert_eq!(
            git(worktree, &["branch", "--show-current"]),
            member["branch"].as_str().unwrap()
        );
        assert_eq!(git(worktree, &["status", "--porcelain"]), "");
        let project_id = pin["project_id"].as_str().unwrap();
        let diff = host
            .get(&format!("{MISSION}/projects/{project_id}/diff"))
            .await;
        assert_eq!(diff["base_commit"], pin["base_commit"]);
        assert_eq!(diff["head_commit"], pin["base_commit"]);
        for section in ["integrated", "staged", "unstaged", "untracked"] {
            assert_eq!(diff[section], json!({"entries": [], "incomplete": false}));
        }
        assert!(!worktree.join(".agents/missions").exists());
        assert_eq!(git(root, &["branch", "--show-current"]), "main");
        assert_eq!(
            git(root, &["worktree", "list", "--porcelain"])
                .lines()
                .filter(|line| line.starts_with("worktree "))
                .count(),
            2
        );
        assert_eq!(
            fs::read_to_string(root.join("source.txt")).unwrap(),
            "uncommitted"
        );
        assert_eq!(
            fs::read_to_string(root.join("notes.txt")).unwrap(),
            "private notes"
        );
    }
    let graph = host
        .poll(&format!("{MISSION}/work-slices"), |snapshot| {
            snapshot["graph_state"] == "failed"
        })
        .await;
    assert_eq!(graph["error_code"], "planning_failed");
    host.stop().await;
    let prompts = case.prompts();
    assert_eq!(prompts.len(), 1);
    assert!(
        prompts[0]["params"]["prompt"]
            .as_array()
            .unwrap()
            .iter()
            .any(|block| block["text"]
                .as_str()
                .is_some_and(|text| text.contains("Plan the approved Build")))
    );
}

async fn assert_retry_blocked(host: &Host) {
    let reply = host
        .post(
            &format!("{MISSION}/leader-retries"),
            &fixture("mission/retry"),
            409,
        )
        .await;
    assert_eq!(reply["code"], "leader_attempt_conflict");
}

#[tokio::test]
async fn specify_restart_and_cancellation_locks_out_legacy_retry_only_while_busy() {
    let case = Case::new();
    case.seed_with_checkouts(true);
    let host = case.start().await;
    let active = running(&host, "hold:busy").await;
    assert_retry_blocked(&host).await;
    let mut cancel = fixture("specify/cancel");
    cancel["expected_turn_id"] = active["turn_id"].clone();
    host.post(&format!("{MISSION}/turns/cancel"), &cancel, 200)
        .await;
    let retry_path = format!("{MISSION}/leader-retries");
    let retry = fixture("mission/retry");
    host.post(&retry_path, &retry, 202).await;
    let reissued = host
        .poll(MISSION, |m| m["leader_attempt"]["status"] == "completed")
        .await;
    assert_ne!(
        reissued["leader_attempt"]["attempt_id"],
        retry["expected_attempt_id"]
    );
    host.post(&retry_path, &retry, 200).await;
    assert_eq!(
        case.messages("Search API and native Client share a contract.")
            .len(),
        1
    );
    host.stop().await;
}

#[tokio::test]
async fn specification_and_authorization_race_delayed_leader_draft_loses_to_user_edit() {
    let case = Case::new();
    case.seed_with_checkouts(false);
    let host = case.start().await;
    let path = format!("{MISSION}/turns");
    let conversation = format!("{MISSION}/conversation");
    let spec = format!("{MISSION}/specification");
    case.hold("draft");
    host.post(&path, &turn("follow:first"), 202).await;
    case.reached("draft").await;
    let saved = save(&host, &save_request(0), 201).await;
    case.release("draft");
    host.poll(&conversation, |v| v["turns"][1]["status"] == "completed")
        .await;

    // The serial dispatcher cannot start the next message until the stale
    // draft has finished. Switch models without changing provider authority.
    let mut second = turn("follow:second");
    second["selection"] = exact_selection();
    host.post(&path, &second, 202).await;
    host.poll(&conversation, |v| v["turns"][2]["status"] == "completed")
        .await;
    assert_eq!(host.get(&spec).await["current"], saved);
    let mut third = turn("follow:third");
    third["selection"] = fixture("mission/approve")["leader_selection"].clone();
    host.post(&path, &third, 202).await;
    let state = host
        .poll(&conversation, |v| v["turns"][3]["status"] == "completed")
        .await;
    assert_eq!(state["turns"].as_array().unwrap().len(), 4);
    for (text, model) in [
        ("follow:first", "small"),
        ("follow:second", "large"),
        ("follow:third", "small"),
    ] {
        let calls = case.messages(text);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["settings"]["model"], model);
    }
    let calls = case.messages("follow:third");
    let context = calls[0]["params"]["prompt"][1]["text"].as_str().unwrap();
    assert_eq!(context.matches("Complete follow:first").count(), 1);
    assert_eq!(context.matches("Complete follow:second").count(), 1);
    host.stop().await;
}
