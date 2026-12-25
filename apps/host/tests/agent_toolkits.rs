//! Real Host, untrusted deterministic ACP subprocess, ordinary HTTP sessions.
mod agent_toolkits_fixtures;
#[allow(dead_code)]
mod support;

use agent_toolkits_fixtures::Host;
use reqwest::Method;
use reylo::sqlx::{
    self,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use serde_json::{Value, json};
use support::{Case, MISSION, fixture, id, turn, until};

const PLAN: &str = "/v1/plan/turns";

#[tokio::test]
async fn scoped_captain_uses_the_ready_index_and_workspace_reader() {
    let case = Case::new();
    case.repositories();
    std::fs::write(
        case.0.join("API/indexed.ts"),
        "export function IndexFixture() { return 1; }\n",
    )
    .unwrap();
    let host = Host::start(&case).await;
    let project = host
        .post("/v1/projects", &json!({"path":case.0.join("API")}), 201)
        .await;
    let request = id();
    host.post(
        PLAN,
        &json!({
            "request_id":request, "text":"plan-indexed", "project_ids":[project["project_id"]]
        }),
        202,
    )
    .await;
    let state = host
        .poll("/v1/plan", |v| {
            v["turns"]
                .as_array()
                .unwrap()
                .iter()
                .any(|turn| turn["request_id"] == request && turn["status"] != "running")
        })
        .await;
    let turn = state["turns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|turn| turn["request_id"] == request)
        .unwrap();
    assert_eq!(
        turn["assistant_text"], "Indexed checkout inspected.",
        "{turn}"
    );
    assert_eq!(turn["status"], "completed", "{turn}");
    host.stop().await;
}

#[tokio::test]
async fn model_preferences_persist_and_a_custom_id_is_selected_by_the_provider() {
    let case = Case::new();
    std::fs::write(case.0.join("role-proof"), "").unwrap();
    let host = Host::start(&case).await;
    let route = "/v1/agents/mistral-vibe/model-preferences";
    let draft = json!({
        "revision":0,"order":["large","small"],"favorites":["hosted/custom"],
        "hidden":["small"],"custom":["hosted/custom"]
    });
    assert_eq!(host.get(route).await["custom"], json!([]));
    let saved = host.request(Method::PUT, route, &draft, 200).await;
    assert_eq!(saved["revision"], 1);
    assert_eq!(saved["hidden"], draft["hidden"]);
    host.request(Method::PUT, route, &draft, 409).await;
    host.request(
        Method::PUT,
        "/v1/agents/antigravity/model-preferences",
        &draft,
        422,
    )
    .await;
    assert_eq!(host.get(route).await, saved);
    host.stop().await;

    let host = Host::start(&case).await;
    assert_eq!(host.get(route).await, saved);
    let prefs = "/v1/agent-preferences";
    let revision = host.get(prefs).await["revision"].clone();
    let selected = json!({
        "profile_id":null,
        "configuration":{"agent_id":"mistral-vibe","model":"hosted/custom","options":{}}
    });
    host.request(
        Method::PUT,
        prefs,
        &json!({
            "request_id":id(),"expected_revision":revision,"pinned_agent_ids":[],
            "default_selection":selected
        }),
        200,
    )
    .await;
    let turn = send_plan(&host, "custom-model").await;
    assert_eq!(turn["status"], "completed", "{turn}");
    assert_eq!(turn["assistant_text"], "hosted/custom:low");
    host.stop().await;
}

#[tokio::test]
async fn registered_checkout_serves_files_git_and_controls_its_scripts() {
    use std::fs;
    use support::git;

    let case = Case::new();
    case.repositories();
    let checkout = case.0.join("API");
    fs::write(checkout.join("source.txt"), "staged source\n").unwrap();
    git(&checkout, &["add", "source.txt"]);
    fs::write(checkout.join("source.txt"), "working source\n").unwrap();
    fs::create_dir_all(checkout.join(".agents")).unwrap();
    fs::write(
        checkout.join(".agents/sakti.json"),
        r#"{"scripts":[{"name":"check","command":"printf project-check","mode":"task","cwd":"."}]}"#,
    ).unwrap();
    let host = Host::start(&case).await;
    let project = host
        .post("/v1/projects", &json!({"path":checkout}), 201)
        .await;
    let id = project["project_id"].as_str().unwrap();
    let base = format!("/v1/projects/{id}");
    let files = host.get(&format!("{base}/files")).await;
    assert!(
        files["paths"]
            .as_array()
            .unwrap()
            .contains(&json!("source.txt"))
    );
    assert_eq!(
        host.get(&format!("{base}/files?path=source.txt")).await["source"],
        "working source\n"
    );
    host.request(
        Method::GET,
        &format!("{base}/files?path=..%2Foutside"),
        &Value::Null,
        400,
    )
    .await;

    let changes = host.get(&format!("{base}/git")).await;
    assert_eq!(changes["staged"]["entries"][0]["path"], "source.txt");
    assert_eq!(changes["unstaged"]["entries"][0]["path"], "source.txt");
    assert_eq!(changes["integrated"]["entries"], json!([]));
    git(&checkout, &["checkout", "--detach", "HEAD"]);
    assert_eq!(
        host.get(&format!("{base}/git")).await["unstaged"]["entries"][0]["path"],
        "source.txt"
    );

    let url = format!("{base}/scripts");
    let inventory = host.get(&url).await;
    assert_eq!(inventory["projects"][0]["scripts"][0]["name"], "check");
    assert_eq!(inventory["runs"], json!([]));
    host.post(
        &url,
        &json!({"action":"run","script_id":format!("{id}:check")}),
        200,
    )
    .await;
    let result = host
        .poll(&url, |value| value["runs"][0]["state"] == "finished")
        .await;
    assert_eq!(result["runs"][0]["output"], "project-check");
    host.stop().await;
}

async fn onboarding_peer(case: &Case) -> Host {
    use std::{fs, os::unix::fs::PermissionsExt};

    let python = fs::read_link(case.0.join("python3")).unwrap();
    let peer = case.0.join("onboarding-pi-peer");
    fs::write(
        &peer,
        format!(
            "#!{}\n{}",
            python.display(),
            include_str!("agent_toolkits_fixtures/onboarding-pi.py")
        ),
    )
    .unwrap();
    fs::set_permissions(&peer, fs::Permissions::from_mode(0o700)).unwrap();
    let pi = case.0.join(".pi/agent");
    fs::create_dir_all(&pi).unwrap();
    fs::write(
        pi.join("models.json"),
        json!({"providers":{"fixture":{
            "baseUrl":"http://127.0.0.1:1/v1",
            "api":"openai-completions",
            "apiKey":"fixture-only",
            "models":[{"id":"onboarding","name":"Onboarding Fixture"},{"id":"second","name":"Second Fixture"}]
        }}})
        .to_string(),
    )
    .unwrap();
    for name in ["API", "Desktop"] {
        let checkout = case.0.join(name);
        fs::write(
            checkout.join("AGENTS.md"),
            "Onboarding fixture instructions\n",
        )
        .unwrap();
        support::git(&checkout, &["add", "AGENTS.md"]);
        support::git(&checkout, &["commit", "-m", "Add fixture guidance"]);
    }
    let host = Host::start(case).await;
    let probe = host.post("/v1/agents/pi/probe", &Value::Null, 200).await;
    assert_eq!(probe["status"], "ready", "{probe}");
    let preferences = "/v1/agent-preferences";
    let revision = host.get(preferences).await["revision"].clone();
    host.request(
        Method::PUT,
        preferences,
        &json!({
            "request_id":id(),"expected_revision":revision,"pinned_agent_ids":[],
            "default_selection":{"profile_id":null,"configuration":{
                "agent_id":"pi","model":"fixture/onboarding","options":{}
            }}
        }),
        200,
    )
    .await;
    host
}

#[tokio::test]
async fn pi_onboarding_keeps_native_history_and_clean_followups_across_host_restart() {
    let case = Case::new();
    case.repositories();
    let host = onboarding_peer(&case).await;
    let checkout = case.0.join("API");
    let project = host
        .post("/v1/projects", &json!({"path":checkout}), 201)
        .await;
    let route = format!(
        "/v1/projects/{}/onboarding",
        project["project_id"].as_str().unwrap()
    );
    let started = host.post(&route, &json!({"action":"prepare"}), 202).await;
    let state = host
        .poll(&route, |value| value["session"]["state"] != "running")
        .await;
    assert_eq!(state["session"]["state"], "discussing", "{state}");
    let first = state["session"]["history"][0]["turn_id"].as_str().unwrap();
    let context = host.get(&format!("/v1/conversation-context/{first}")).await;
    assert_eq!(context["prepared_input"]["session_transition"], "started");
    assert_eq!(context["prepared_input"]["instruction_delivery"], "native");
    assert!(
        context["prepared_input"]["host_instructions"]
            .as_str()
            .unwrap()
            .contains("Project Onboarding agent")
    );
    assert_eq!(count(&case, "codemode_runs").await, 1);
    host.stop().await;

    let host = Host::start(&case).await;
    let session = format!(
        "/v1/missions/{}/onboarding",
        started["mission_id"].as_str().unwrap()
    );
    assert_eq!(
        host.get(&session).await["session"]["history"][0]["turn_id"],
        first
    );
    let mission = started["mission_id"].as_str().unwrap();
    let fault = case.0.join(format!("before-offer-{mission}"));
    std::fs::write(&fault, "").unwrap();
    host.post(&session, &json!({"action":"message","text":"hi?"}), 202)
        .await;
    let failed = host
        .poll(&session, |v| v["session"]["state"] == "failed")
        .await;
    host.poll("/v1/workspace/recovery", |v| {
        v["items"][0]["state"] == "resumable"
    })
    .await;
    std::fs::remove_file(fault).unwrap();
    let request = json!({"request_id":id(),"items":[{"scope":"onboarding","mission_id":mission,"attempt_id":failed["session"]["attempt"]}]});
    let receipt = host
        .post("/v1/workspace/recovery/resume-all", &request, 200)
        .await;
    assert_eq!(receipt["results"][0]["outcome"], "resumed", "{receipt}");
    let state = host
        .poll(&session, |value| value["session"]["state"] != "running")
        .await;
    assert_eq!(state["session"]["state"], "discussing", "{state}");
    let last = &state["session"]["history"][1];
    assert_eq!(last["turn_id"], failed["session"]["attempt"]);
    assert_eq!(
        last["continuation_ids"],
        json!([state["session"]["attempt"]])
    );
    assert_eq!(last["assistant"], "Hi! I still have the project guidance.");
    assert_eq!(last["user"], "hi?");
    let context = host
        .get(&format!(
            "/v1/conversation-context/{}",
            state["session"]["attempt"].as_str().unwrap()
        ))
        .await;
    assert_eq!(context["prepared_input"]["session_transition"], "continued");
    assert_eq!(context["prepared_input"]["adapter_input"]["message"], "hi?");
    assert_eq!(count(&case, "codemode_runs").await, 2);
    host.stop().await;
}

#[tokio::test]
async fn onboarding_picker_switch_seeds_once_and_never_reopens_a_behind_b() {
    let case = Case::new();
    case.repositories();
    let host = onboarding_peer(&case).await;
    let project = host
        .post("/v1/projects", &json!({"path":case.0.join("API")}), 201)
        .await;
    let route = format!(
        "/v1/projects/{}/onboarding",
        project["project_id"].as_str().unwrap()
    );
    let start = host.post(&route, &json!({"action":"start"}), 202).await;
    let mission = start["mission_id"].as_str().unwrap();
    let route = format!("/v1/missions/{mission}/onboarding");
    let wait = |v: &Value| v["session"]["state"] != "running";
    let first = host.poll(&route, wait).await;
    assert_eq!(first["session"]["state"], "discussing", "{first}");
    for (model, text, transition) in [
        ("second", "adopt indigo", "replacement"),
        ("onboarding", "what did B choose?", "replacement"),
        ("onboarding", "thanks!", "continued"),
    ] {
        host.post(
            &route,
            &json!({"action":"message","text":text,"selection":{"profile_id":null,
            "configuration":{"agent_id":"pi","model":format!("fixture/{model}"),"options":{}}}}),
            202,
        )
        .await;
        let result = host.poll(&route, wait).await;
        assert_eq!(result["mission_id"], mission);
        assert_eq!(result["session"]["state"], "discussing", "{result}");
        let id = result["session"]["attempt"].as_str().unwrap();
        let capture = host.get(&format!("/v1/conversation-context/{id}")).await;
        assert_eq!(
            capture["prepared_input"]["session_transition"], transition,
            "{capture}"
        );
    }
    let bytes = std::fs::read_to_string(case.0.join(format!("sessions-{mission}"))).unwrap();
    let rows: Vec<Value> = bytes
        .lines()
        .map(|v| serde_json::from_str(v).unwrap())
        .collect();
    assert_eq!(rows.len(), 4);
    assert_eq!(
        rows.iter()
            .map(|r| r["loaded"].as_bool().unwrap())
            .collect::<Vec<_>>(),
        [false, false, false, true]
    );
    assert_ne!(rows[0]["session"], rows[2]["session"]);
    assert_eq!(rows[2]["session"], rows[3]["session"]);
    assert!(
        rows[1]["wire"]
            .as_str()
            .unwrap()
            .contains("Read AGENTS.md and found the fixture project.")
    );
    assert!(
        rows[2]["wire"]
            .as_str()
            .unwrap()
            .contains("Decision B: use INDIGO")
    );
    assert_eq!(rows[3]["wire"], "thanks!");
    let visible = host.get(&route).await;
    assert_eq!(visible["session"]["history"][1]["user"], "adopt indigo");
    assert_eq!(
        visible["session"]["history"][1]["assistant"],
        "Decision B: use INDIGO for project icons."
    );
    assert_eq!(visible["session"]["history"].as_array().unwrap().len(), 4);
    host.stop().await;
}

#[tokio::test]
async fn recovery_fences_exact_snapshot_and_never_replays_an_accepted_pi_prompt() {
    use std::fs;
    const LIST: &str = "/v1/workspace/recovery";
    const RESUME: &str = "/v1/workspace/recovery/resume-all";
    let case = Case::new();
    case.repositories();
    let host = onboarding_peer(&case).await;
    fs::write(case.0.join("before-offer-all"), "").unwrap();
    let mut routes = Vec::new();
    for name in ["API", "Desktop"] {
        let p = host
            .post("/v1/projects", &json!({"path":case.0.join(name)}), 201)
            .await;
        routes.push(format!(
            "/v1/projects/{}/onboarding",
            p["project_id"].as_str().unwrap()
        ));
    }
    for route in routes {
        host.post(&route, &json!({"action":"start"}), 202).await;
        host.poll(&route, |v| v["session"]["state"] == "failed")
            .await;
    }
    let rows = host
        .poll(LIST, |v| {
            v["items"].as_array().is_some_and(|a| a.len() == 2)
        })
        .await;
    assert!(
        rows["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["state"] == "resumable")
    );
    assert_eq!(count(&case, "codemode_runs").await, 0);
    host.stop().await;
    fs::remove_file(case.0.join("before-offer-all")).unwrap();
    let host = Host::start(&case).await;
    assert_eq!(host.get(LIST).await, rows);
    let targets: Vec<Value> = rows["items"].as_array().unwrap().iter().map(|r|
        json!({"scope":"onboarding","mission_id":r["mission_id"],"attempt_id":r["attempt_id"]})).collect();
    let first = targets[0]["mission_id"].as_str().unwrap();
    let second = targets[1]["mission_id"].as_str().unwrap();
    let first_route = format!("/v1/missions/{first}/onboarding");
    let second_route = format!("/v1/missions/{second}/onboarding");
    let prompts = case.0.join(format!("prompts-{second}"));
    assert!(!prompts.exists());
    // First sorted target is no longer eligible: no widening after a click.
    host.post(
        &first_route,
        &json!({"action":"set_permission_mode","attempt":targets[0]["attempt_id"],
              "permission_mode":"full_access"}),
        200,
    )
    .await;
    let request = json!({"request_id":id(),"items":[targets[1],targets[0]]});
    let (a, b) = tokio::join!(
        host.post(RESUME, &request, 200),
        host.post(RESUME, &request, 200)
    );
    assert_eq!(a, b);
    assert_eq!(a["results"][0]["outcome"], "blocked");
    assert_eq!(a["results"][1]["outcome"], "resumed", "{a}");
    assert_eq!(a["results"][1]["attempt_id"], targets[1]["attempt_id"]);
    let success = host
        .poll(&second_route, |v| v["session"]["state"] == "discussing")
        .await;
    assert_eq!(success["session"]["history"].as_array().unwrap().len(), 1);
    assert_eq!(
        success["session"]["history"][0]["turn_id"],
        targets[1]["attempt_id"]
    );
    assert_eq!(
        success["session"]["history"][0]["continuation_ids"],
        json!([success["session"]["attempt"]])
    );
    assert_eq!(count(&case, "codemode_runs").await, 1);
    assert_eq!(fs::read_to_string(&prompts).unwrap().lines().count(), 1);
    let canonical = json!({"request_id":request["request_id"],"items":targets});
    assert_eq!(host.post(RESUME, &canonical, 200).await, a);
    host.post(
        RESUME,
        &json!({"request_id":request["request_id"],"items":[targets[1]]}),
        409,
    )
    .await;
    let alias = host
        .post(
            RESUME,
            &json!({"request_id":id(),"items":[targets[1]]}),
            200,
        )
        .await;
    assert_eq!(alias["results"][0]["outcome"], "stale");
    // An explicit human message can try again, but login requirements cannot
    // be silently converted to a replayable transport interruption.
    fs::write(case.0.join(format!("require-login-{first}")), "").unwrap();
    host.post(
        &first_route,
        &json!({"action":"message","text":"Check sign-in"}),
        202,
    )
    .await;
    let login = host
        .poll(&first_route, |v| v["session"]["state"] == "failed")
        .await;
    let login_target =
        json!({"scope":"onboarding","mission_id":first,"attempt_id":login["session"]["attempt"]});
    let rows = host
        .poll(LIST, |v| {
            v["items"].as_array().is_some_and(|a| {
                a.iter().any(|r| {
                    r["attempt_id"] == login["session"]["attempt"] && r["state"] == "blocked"
                })
            })
        })
        .await;
    assert!(
        rows["items"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("Sign in")
    );
    host.post(
        &first_route,
        &json!({"action":"cancel","attempt":login["session"]["attempt"]}),
        200,
    )
    .await;
    let cancelled = host
        .post(
            RESUME,
            &json!({"request_id":id(),"items":[login_target]}),
            200,
        )
        .await;
    assert_eq!(cancelled["results"][0]["outcome"], "stale");
    // Previous successful kickoff checkpoint does NOT prove this follow-up
    // wasn't accepted. Kill the real Host after a tool call and persisted text.
    fs::write(case.0.join(format!("hold-after-tool-{second}")), "").unwrap();
    host.post(
        &second_route,
        &json!({"action":"message","text":"hi?"}),
        202,
    )
    .await;
    let partial = host
        .poll(&second_route, |v| {
            v["session"]["history"][1]["assistant"] == "Partial after project read."
        })
        .await;
    let switch = json!({"action":"message","text":"continue with another model","selection":{
        "profile_id":null,"configuration":{"agent_id":"pi","model":"fixture/second","options":{}}}});
    host.post(&second_route, &switch, 409).await;
    drop(host);
    let host = Host::start(&case).await;
    // After 59048b24, an explicit human message may start a fresh session after restart;
    // automatic recovery remains fenced below and must not replay the accepted prompt.
    let blocked = host.get(LIST).await;
    assert_eq!(blocked["items"].as_array().unwrap().len(), 1);
    assert_eq!(blocked["items"][0]["state"], "blocked");
    assert_eq!(
        blocked["items"][0]["attempt_id"],
        partial["session"]["attempt"]
    );
    assert_eq!(
        host.get(&second_route).await["session"]["history"],
        partial["session"]["history"]
    );
    let ask = json!({"request_id":id(),"items":[{"scope":"onboarding","mission_id":second,"attempt_id":partial["session"]["attempt"]}]});
    let denial = host.post(RESUME, &ask, 200).await;
    assert_eq!(denial["results"][0]["outcome"], "blocked");
    assert_eq!(host.post(RESUME, &canonical, 200).await, a);
    assert_eq!(count(&case, "codemode_runs").await, 2);
    assert_eq!(fs::read_to_string(prompts).unwrap().lines().count(), 2);
    assert!(!case.0.join(format!("prompts-{first}")).exists());
    host.stop().await;
}

#[tokio::test]
async fn project_onboarding_review_survives_restart_and_commits_only_pending_setup() {
    use std::fs;
    use support::git;

    let case = Case::new();
    case.repositories();
    fs::write(case.0.join("role-proof"), "").unwrap();
    let checkout = case.0.join("API");
    fs::write(
        case.0.join(".gitconfig"),
        "[user]\nname = Onboarding\nemail = setup@example.invalid\n",
    )
    .unwrap();
    git(&checkout, &["add", "source.txt"]);
    let host = Host::start(&case).await;
    let skill_id = id();
    let directory = case.0.join("data/skills").join(&skill_id);
    fs::create_dir_all(&directory).unwrap();
    fs::write(
        directory.join("SKILL.md"),
        "---\nname: tdd\ndescription: Use for test-first development.\n---\nTest workflow fixture.\n",
    ).unwrap();
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(case.0.join("data/host.sqlite3"))
                .create_if_missing(true),
        )
        .await
        .unwrap();
    sqlx::query("INSERT INTO managed_skills VALUES (?1,'example/workflow','tdd','TDD',1)")
        .bind(&skill_id)
        .execute(&db)
        .await
        .unwrap();
    db.close().await;
    let project = host
        .post("/v1/projects", &json!({"path":checkout}), 201)
        .await;
    let route = format!(
        "/v1/projects/{}/onboarding",
        project["project_id"].as_str().unwrap()
    );
    let prefs = "/v1/agent-preferences";
    let revision = host.get(prefs).await["revision"].clone();
    let selected = json!({"profile_id":null,"configuration":{"agent_id":"mistral-vibe","model":"large","options":{"thinking":"high"}}});
    let preferences = host
        .request(
            Method::PUT,
            prefs,
            &json!({
                "request_id":id(),"expected_revision":revision,"pinned_agent_ids":[],
                "default_selection":null,"plan_selection":null
            }),
            200,
        )
        .await;
    let rejected = host.post(&route, &json!({"action":"prepare"}), 409).await;
    assert_eq!(
        rejected["message"],
        "Set an available default agent in Providers first."
    );
    let preflight = host.get(&route).await;
    assert!(preflight["mission_id"].is_null());
    let start =
        json!({"action":"start","token":preflight["changes"]["token"],"commit_existing":false});
    assert_eq!(host.post(&route, &start, 409).await, rejected);
    assert_eq!(
        host.get("/v1/missions?view=board").await["cards"],
        json!([])
    );
    host.request(
        Method::PUT,
        prefs,
        &json!({
            "request_id":id(),"expected_revision":preferences["revision"],"pinned_agent_ids":[],
            "default_selection":selected
        }),
        200,
    )
    .await;
    let preflight = host.get(&route).await;
    // No blocking pre-flight dirty modal; dirty paths surface inside the live session.
    assert_eq!(preflight["changes"]["entries"], json!([]));
    // Legacy auto-commit on start is forbidden; dirty commits require explicit confirmation.
    host.post(
        &route,
        &json!({"action":"start","token":preflight["changes"]["token"],"commit_existing":true}),
        409,
    )
    .await;
    // Wave 3 starts Onboarding immediately in a detached worktree at HEAD.
    let created = host.post(&route, &json!({"action":"prepare"}), 202).await;
    let mission_id = created["mission_id"].as_str().unwrap();
    assert_eq!(created["status"], "running");
    assert_ne!(mission_id, project["project_id"].as_str().unwrap());
    let mission = format!("/v1/missions/{mission_id}");
    let detail = host.get(&mission).await;
    assert_eq!(detail["phase"], "onboarding");
    assert_eq!(detail["workflow"], "onboarding");
    assert_eq!(detail["project"]["project_id"], project["project_id"]);
    let board = host.get("/v1/missions?view=board").await;
    assert_eq!(board["cards"][0]["mission_id"], mission_id);
    assert_eq!(board["cards"][0]["column"], "in_progress");
    let route = format!("{mission}/onboarding");
    // Unenrolled runtime (mistral-vibe) fails closed without touching the main checkout.
    let failed = host
        .poll(&route, |value| value["session"]["state"] == "failed")
        .await;
    assert_eq!(
        failed["session"]["dirty_checkout"],
        json!(["M  source.txt", "?? notes.txt"])
    );
    assert!(
        failed["session"]["notice"]
            .as_str()
            .unwrap()
            .contains("Code Mode")
    );
    let path = case.0.join("data/onboarding-worktrees").join(mission_id);
    assert!(path.is_dir());
    assert!(!checkout.join("AGENTS.md").exists());
    assert_eq!(
        git(&checkout, &["diff", "--cached", "--name-only"]),
        "source.txt"
    );
    assert!(checkout.join("notes.txt").is_file());
    host.post(
        &route,
        &json!({"action":"start","token":preflight["changes"]["token"],"commit_existing":false}),
        409,
    )
    .await;
    host.post(&route, &json!({"action":"confirm","proposal_id":id()}), 409)
        .await;
    assert_eq!(
        host.post(&route, &json!({"action":"prepare"}), 200).await["status"],
        "prepared"
    );
    host.stop().await;

    let host = Host::start(&case).await;
    let reloaded = host.get(&route).await;
    assert_eq!(reloaded["mission_id"], mission_id);
    assert_eq!(reloaded["session"]["state"], "failed");
    assert!(path.is_dir());
    assert!(!checkout.join("AGENTS.md").exists());
    host.post(
        &route,
        &json!({"action":"cancel","attempt":reloaded["session"]["attempt"]}),
        200,
    )
    .await;
    assert!(!path.exists());
    assert_eq!(host.get(&route).await["session"]["state"], "cancelled");
    assert_eq!(
        git(&checkout, &["diff", "--cached", "--name-only"]),
        "source.txt"
    );
    assert!(checkout.join("notes.txt").is_file());
    host.stop().await;
}

#[tokio::test]
async fn mission_scripts_run_restart_stop_and_keep_output() {
    use std::{fs, os::unix::fs::PermissionsExt, path::Path};

    let case = Case::new();
    case.repositories();
    case.seed_mission();
    // A deterministic package-manager peer verifies argv and executes a real
    // child without depending on npm, node_modules, or external services.
    let npm = case.0.join("npm");
    let python = fs::read_link(case.0.join("python3")).unwrap();
    fs::write(&npm, format!(
        "#!{}\nimport os, sys, time\nassert sys.argv[1:] == ['run', 'app:dev']\nprint(os.getcwd(), flush=True)\nwhile True: time.sleep(1)\n",
        python.display()
    )).unwrap();
    fs::set_permissions(npm, fs::Permissions::from_mode(0o700)).unwrap();
    let host = Host::start(&case).await;
    let spec = format!("{MISSION}/specification");
    let revision = save(&host, &spec, 0).await;
    host.post(
        &format!("{spec}/approval"),
        &json!({"request_id":id(),"revision":revision["revision"]}),
        200,
    )
    .await;
    let preview = host.get(&format!("{MISSION}/build-preview")).await;
    let build = format!("{MISSION}/build");
    host.post(&build, &json!({
        "request_id":id(),"specification_revision":revision["revision"],"projects":preview["projects"]
    }), 202).await;
    let ready = host.poll(&build, |value| value["status"] == "ready").await;
    let member = &ready["projects"][0];
    let tree = member["path"].as_str().unwrap();
    fs::write(
        Path::new(tree).join("package.json"),
        json!({
            "packageManager":"npm@10",
            "scripts":{"app:dev":"example", "app:logs":"example"},
            "sakti":{"scriptGroups":{"App + Logs":["app:dev","app:logs"]}}
        })
        .to_string(),
    )
    .unwrap();

    let status = format!("{MISSION}/scripts");
    let inventory = host.get(&status).await;
    let project = inventory["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|project| project["id"] == member["project_id"])
        .unwrap();
    assert_eq!(project["scripts"][0]["state"], "idle");
    assert_eq!(project["splits"][0]["name"], "App + Logs");
    assert_eq!(inventory["runs"], json!([]));
    let script_id = &project["scripts"][0]["id"];
    let control = |action| json!({"action":action,"script_id":script_id});
    let first = host.post(&status, &control("run"), 200).await;
    let repeat = host.post(&status, &control("run"), 200).await;
    assert_eq!(first["run"]["run_id"], repeat["run"]["run_id"]);
    host.poll(&status, |value| {
        value["runs"][0]["output"]
            .as_str()
            .is_some_and(|output| output.contains(tree))
    })
    .await;
    let restarted = host.post(&status, &control("restart"), 200).await;
    assert_ne!(first["run"]["run_id"], restarted["run"]["run_id"]);
    host.poll(&status, |value| {
        value["runs"][0]["output"]
            .as_str()
            .is_some_and(|output| output.contains(tree))
    })
    .await;
    let stopped = host.post(&status, &control("stop"), 200).await;
    assert_eq!(stopped["run"]["state"], "stopped");
    let saved = host.get(&status).await;
    assert_eq!(saved["runs"][0]["run_id"], restarted["run"]["run_id"]);
    assert!(saved["runs"][0]["output"].as_str().unwrap().contains(tree));
    fs::create_dir(Path::new(tree).join(".agents")).unwrap();
    fs::create_dir(Path::new(tree).join("nested")).unwrap();
    fs::write(
        Path::new(tree).join(".agents/sakti.json"),
        json!({"scripts":{"check":{"command":"pwd","cwd":"nested"}}}).to_string(),
    )
    .unwrap();
    let catalog = host.get(&status).await;
    let found = catalog["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|project| project["id"] == member["project_id"])
        .unwrap();
    assert_eq!(found["scripts"][0]["name"], "check");
    let run = host
        .post(
            &status,
            &json!({"action":"run","script_id":found["scripts"][0]["id"]}),
            200,
        )
        .await;
    host.poll(&status, |value| {
        value["runs"].as_array().unwrap().iter().any(|item| {
            item["run_id"] == run["run"]["run_id"]
                && item["output"]
                    .as_str()
                    .is_some_and(|output| output.contains(&format!("{tree}/nested")))
        })
    })
    .await;
    host.stop().await;
}

#[tokio::test]
async fn leader_retries_only_the_explicitly_requested_failed_build() {
    let case = Case::new();
    case.repositories();
    let mission = case.seed_mission();
    let host = Host::start(&case).await;
    let spec = format!("{MISSION}/specification");
    let revision = save(&host, &spec, 0).await;
    host.post(
        &format!("{spec}/approval"),
        &json!({"request_id":id(),"revision":revision["revision"]}),
        200,
    )
    .await;
    let preview = host.get(&format!("{MISSION}/build-preview")).await;
    let branch = format!(
        "sakti/m/{}/{}",
        mission["mission_id"].as_str().unwrap(),
        preview["projects"][0]["project_id"].as_str().unwrap()
    );
    let api = case.0.join("API");
    support::git(&api, &["branch", &branch]);
    let path = format!("{MISSION}/build");
    let authorized = host.post(&path, &json!({
        "request_id":id(),"specification_revision":revision["revision"],"projects":preview["projects"]
    }), 202).await;
    host.poll(&path, |value| value["status"] == "failed").await;
    support::git(&api, &["branch", "-d", &branch]);
    let turns = format!("{MISSION}/turns");
    let mut request = turn("recover-build");
    request["recovery_build_id"] = json!(id());
    assert_eq!(
        host.post(&turns, &request, 409).await["code"],
        "build_recovery_stale"
    );
    request["recovery_build_id"] = authorized["build_id"].clone();
    let accepted = host.post(&turns, &request, 202).await;
    let reply = reference_turn(&host, &accepted, "completed").await;
    assert_eq!(
        reply["assistant_text"],
        "The Host queued the preparation retry."
    );
    let ready = host.poll(&path, |value| value["status"] == "ready").await;
    assert_eq!(ready["build_id"], authorized["build_id"]);
    for (ready, original) in ready["projects"]
        .as_array()
        .unwrap()
        .iter()
        .zip(preview["projects"].as_array().unwrap())
    {
        assert_eq!(ready["base_commit"], original["base_commit"]);
    }
    assert_eq!(count(&case, "build_operations").await, 2);
    assert_eq!(
        host.post(&turns, &request, 200).await["turn_id"],
        accepted["turn_id"]
    );
    host.stop().await;
}

async fn count(case: &Case, table: &str) -> i64 {
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(case.database())
                .read_only(true),
        )
        .await
        .unwrap();
    let value = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
        .fetch_one(&db)
        .await
        .unwrap();
    db.close().await;
    value
}

async fn save(host: &Host, spec: &str, expected: u32) -> Value {
    let body = json!({
        "request_id":id(),"expected_revision":expected,
        "content":{"markdown":format!("Saved revision {}",expected+1),"projects":[]}
    });
    host.request(Method::PUT, spec, &body, 201).await
}

async fn save_orchestration_spec(host: &Host, spec: &str, project_id: &str) -> Value {
    let body = json!({
        "request_id":id(),"expected_revision":0,
        "content":{"markdown":"Build the API.","projects":[],"deliverables":[
            {"id":"schema","title":"Callable API schema","project_id":project_id,"requires":[],"reference_ids":[]},
            {"id":"api","title":"API implementation","project_id":project_id,"requires":["schema"],"reference_ids":[]}
        ]}
    });
    host.request(Method::PUT, spec, &body, 201).await
}

async fn completed(host: &Host, path: &str, turn: &Value) {
    host.poll(&format!("{path}/conversation"), |v| {
        v["turns"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["turn_id"] == turn["turn_id"] && t["status"] == "completed")
    })
    .await;
}

#[tokio::test]
async fn role_plan_uses_real_preferences_without_projects_and_retains_history() {
    let case = Case::new();
    std::fs::write(case.0.join("role-proof"), "").unwrap();
    let host = Host::start(&case).await;
    let prefs = "/v1/agent-preferences";
    let chosen = json!({"agent_id":"mistral-vibe","model":"large","options":{"thinking":"high"}});
    let created = host
        .post(
            "/v1/agent-profiles",
            &json!({"request_id":id(),"name":"plan","selection":chosen}),
            201,
        )
        .await;
    let selection = json!({"profile_id":created["profile_id"],"configuration":chosen});
    let update = |revision, plan: Value| {
        json!({
            "request_id":id(),"expected_revision":revision,
            "default_selection":null,"pinned_agent_ids":[],"plan_selection":plan
        })
    };
    let revision = host.get(prefs).await["revision"].as_u64().unwrap();
    let saved = host
        .request(
            Method::PUT,
            prefs,
            &update(revision, selection.clone()),
            200,
        )
        .await;
    assert_eq!(saved["plan_selection"], selection);
    assert!(saved["verify_selection"].is_null());
    let models = &host.get("/v1/plan").await["models"];
    assert_eq!(models["scoped"], selection);
    assert_eq!(models["unscoped"], selection);
    let skill = id();
    let directory = case.0.join("data/skills").join(&skill);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("SKILL.md"),
        "---\nname: plan-fixture\ndescription: >\n  Use for a plan\n  fixture.\n---\n# Example skill\n").unwrap();
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(case.database())
                .create_if_missing(true),
        )
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO managed_skills (id,source,slug,name,enabled)
         VALUES (?1,'owner/repo','plan-fixture','Plan fixture',1)",
    )
    .bind(&skill)
    .execute(&db)
    .await
    .unwrap();
    db.close().await;
    let first = send_plan(&host, "first").await;
    assert_eq!(first["status"], "completed", "{first}");
    assert_eq!(first["assistant_text"], "large:high");
    host.request(
        Method::PUT,
        &format!("/v1/skills/managed/{skill}"),
        &json!({"enabled":false}),
        200,
    )
    .await;
    let changed = json!({"profile_id":null,"configuration":{
        "agent_id":"mistral-vibe","model":"small","options":{"thinking":"low"}
    }});
    host.request(
        Method::PUT,
        prefs,
        &update(revision + 1, changed.clone()),
        200,
    )
    .await;
    host.stop().await;
    let reopened = Host::start(&case).await;
    assert_eq!(
        reopened.get("/v1/plan").await["models"]["unscoped"],
        changed
    );
    let context = |turn: &Value| {
        format!(
            "/v1/conversation-context/{}",
            turn["request_id"].as_str().unwrap()
        )
    };
    let saved = reopened.get(&context(&first)).await;
    assert_eq!(saved["transcript"]["user"], "first");
    assert_eq!(saved["transcript"]["assistant"], "large:high");
    assert_eq!(saved["prepared_input"]["selection"], chosen);
    assert_eq!(saved["prepared_input"]["effective_model"], "large");
    assert!(
        saved["prepared_input"]["host_instructions"]
            .as_str()
            .unwrap()
            .contains("You are Captain")
    );
    let adapter = saved["prepared_input"]["adapter_input"][0]["text"]
        .as_str()
        .unwrap();
    assert!(adapter.contains("sakti_codemode"));
    assert!(adapter.contains("Additional scoped Host functions"));
    assert!(adapter.contains("skill.read"));
    assert_eq!(
        saved["prepared_input"]["adapter_input"][1]["text"],
        "Completed Host exchanges (JSON): []"
    );
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(case.database())
                .read_only(true),
        )
        .await
        .unwrap();
    let (code, result): (String, String) = sqlx::query_as(
        "SELECT code, return_preview FROM codemode_runs WHERE scope='plan' AND turn_id=? AND status='completed'",
    )
    .bind(first["request_id"].as_str().unwrap())
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(code.contains("skill.read") && code.contains("plan-fixture"));
    assert!(result.contains("Example skill"));
    assert!(saved["prepared_input"]["usage"].is_null());
    reopened
        .request(
            Method::GET,
            &format!("/v1/conversation-context/{}", id()),
            &Value::Null,
            404,
        )
        .await;
    let next = send_plan(&reopened, "next").await;
    assert_eq!(next["status"], "completed");
    assert_eq!(next["assistant_text"], "small:low");
    let saved = reopened.get(&context(&next)).await;
    assert_eq!(saved["transcript"]["user"], "next");
    assert_eq!(
        saved["prepared_input"]["selection"],
        changed["configuration"]
    );
    let history = saved["prepared_input"]["adapter_input"][1]["text"]
        .as_str()
        .unwrap();
    let history: Value = serde_json::from_str(
        history
            .strip_prefix("Completed Host exchanges (JSON): ")
            .unwrap(),
    )
    .unwrap();
    assert_eq!(history, json!([{"user":"first","assistant":"large:high"}]));
    for (turn, selected) in [(first, selection), (next, changed)] {
        let raw: String = sqlx::query_scalar(
            "SELECT selection_json FROM plan_answer_selections WHERE request_id=? AND configured=1",
        )
        .bind(turn["request_id"].as_str().unwrap())
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(serde_json::from_str::<Value>(&raw).unwrap(), selected);
    }
    db.close().await;
    assert_eq!(count(&case, "mission_approvals").await, 0);
    reopened.stop().await;
}

#[tokio::test]
async fn codemode_decisions_survive_restart_and_require_exact_human_approval() {
    let case = Case::new();
    std::fs::write(case.0.join("orchestration-provider"), "").unwrap();
    case.repositories();
    let host = Host::start(&case).await;
    let project = host
        .post("/v1/projects", &json!({"path":case.0.join("API")}), 201)
        .await;
    for (text, state) in [("plan-fail", "failed"), ("plan-invalid", "completed")] {
        let request = json!({"request_id":id(),"text":text});
        host.post(PLAN, &request, 202).await;
        host.poll("/v1/plan", |v| {
            v["turns"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["request_id"] == request["request_id"] && t["status"] == state)
        })
        .await;
        assert_eq!(count(&case, "toolkit_plan_decisions").await, 0);
    }

    let other = host
        .post("/v1/projects", &json!({"path":case.0.join("Desktop")}), 201)
        .await;
    std::fs::write(
        case.0.join("excluded"),
        other["project_id"].as_str().unwrap(),
    )
    .unwrap();
    case.hold("plan-stage");
    case.hold("explore-child");
    let origin = id();
    let request = json!({
        "request_id":origin,"text":"plan-stage","project_ids":[project["project_id"]]
    });
    host.post(PLAN, &request, 202).await;
    until(
        || {
            if let Ok(error) = std::fs::read_to_string(case.0.join("peer-error")) {
                panic!("Explore fixture failed: {error}");
            }
            case.0.join("reached-explore-child").exists()
        },
        "Explore subagent",
    )
    .await;
    let plan = host.get("/v1/plan").await;
    let exploring = plan["turns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|turn| turn["request_id"] == origin)
        .unwrap();
    let child = exploring["activity"]["calls"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|call| call.get("explore_run"))
        .unwrap();
    assert_eq!(child["title"], "Trace source");
    assert_eq!(child["status"], "running");
    assert!(child["ended_ms"].is_null());
    case.release("explore-child");
    case.reached("plan-stage").await;
    let plan_activity = host.get("/v1/plan").await;
    let running = plan_activity["turns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|turn| turn["request_id"] == origin)
        .unwrap();
    assert_eq!(running["status"], "running");
    assert!(running["activity"]["ended_ms"].is_null());
    let calls = running["activity"]["calls"].as_array().unwrap();
    for (name, status) in [
        ("subagent.run", "completed"),
        ("mission.propose", "completed"),
    ] {
        assert!(
            calls
                .iter()
                .any(|call| call["name"] == name && call["status"] == status)
        );
    }
    assert!(calls.iter().all(|call| call["path"].is_null()));
    let completed_child: Vec<_> = calls
        .iter()
        .filter_map(|call| call.get("explore_run"))
        .collect();
    assert_eq!(completed_child.len(), 2);
    assert_eq!(completed_child[0]["id"], child["id"]);
    assert_eq!(completed_child[0]["status"], "completed");
    assert_eq!(
        completed_child[0]["reply"],
        "Found source.txt in the working tree."
    );
    assert_eq!(completed_child[1]["preset"], "general");
    assert_eq!(
        completed_child[1]["reply"],
        "The smaller change is easier to review."
    );
    assert_eq!(count(&case, "subagent_runs").await, 2);
    let query = format!("/v1/mission-proposals?origin_request_id={origin}");
    assert_eq!(host.get(&query).await["proposals"], json!([]));
    assert_eq!(count(&case, "toolkit_plan_decisions").await, 0);
    case.release("plan-stage");
    let proposals = host.poll(&query, |v| v["proposals"][0].is_object()).await;
    let draft = &proposals["proposals"][0];
    assert_eq!(draft["status"], "draft");
    assert_eq!(draft["brief"]["title"], "Scoped draft");
    assert_eq!(draft["origin_request_id"], origin);
    assert_eq!(draft["brief"]["exploration_ids"], json!([]));
    assert_eq!(draft["projects"][0]["project_id"], project["project_id"]);
    assert_eq!(draft["projects"][0]["base_branch"], "refs/heads/main");
    let plan_turn = host.post(PLAN, &request, 200).await;
    assert_eq!(plan_turn["status"], "completed");
    assert_eq!(plan_turn["activity"]["calls"].as_array(), Some(calls));
    assert!(plan_turn["activity"]["ended_ms"].is_u64());
    assert_eq!(count(&case, "mission_proposals").await, 1);
    assert_eq!(count(&case, "mission_approvals").await, 0);
    assert!(!case.0.join("auto-proposal").exists());

    let approve = format!(
        "/v1/mission-proposals/{}/approval",
        draft["proposal_id"].as_str().unwrap()
    );
    let mut choice = fixture("mission/approve");
    choice["permission_mode"] = json!("accept_edits");
    choice["revision"] = json!(2);
    host.post(&approve, &choice, 409).await;
    choice["revision"] = draft["revision"].clone();
    let accepted = host.post(&approve, &choice, 201).await;
    let mission = &accepted["mission"];
    assert_eq!(mission["brief"], draft["brief"]);
    assert_eq!(mission["projects"], draft["projects"]);
    let path = format!("/v1/missions/{}", mission["mission_id"].as_str().unwrap());
    host.poll(&path, |m| m["leader_attempt"]["status"] == "completed")
        .await;
    let spec = format!("{path}/specification");
    let project_id = project["project_id"].as_str().unwrap();
    let revision = save_orchestration_spec(&host, &spec, project_id).await;
    let turns = format!("{path}/turns");
    let message = turn(&format!("review:{project_id}"));
    let reply = host.post(&turns, &message, 202).await;
    completed(&host, &path, &reply).await;
    let specify_turn = host.post(&turns, &message, 200).await;
    assert_eq!(specify_turn["turn_id"], reply["turn_id"]);
    assert!(
        specify_turn["assistant_text"]
            .as_str()
            .unwrap()
            .contains("saved for revision 1")
    );
    let calls = specify_turn["activity"]["calls"].as_array().unwrap();
    assert!(
        calls
            .iter()
            .any(|call| call["name"] == "specify.submit" && call["status"] == "completed")
    );
    let again = host
        .post(&turns, &turn(&format!("repeat:{project_id}")), 202)
        .await;
    completed(&host, &path, &again).await;
    assert_eq!(count(&case, "orchestration_submissions").await, 1);
    assert!(!case.0.join("draft-pass").exists());
    host.stop().await;

    let host = Host::start(&case).await;
    assert_eq!(
        host.post(PLAN, &request, 200).await["activity"],
        plan_turn["activity"]
    );
    assert_eq!(
        host.post(&turns, &message, 200).await["activity"],
        specify_turn["activity"]
    );
    assert_eq!(count(&case, "mission_proposals").await, 1);
    let state = host.get(&spec).await;
    assert_eq!(state["current"], revision);
    assert_eq!(state["orchestration_submission"]["revision"], 1);
    assert!(state["approved_revision"].is_null());
    let preview = host.get(&format!("{path}/build-preview")).await;
    assert_eq!(preview["specification"], revision);
    let mut build = json!({
        "request_id":id(),"specification_revision":2,"projects":preview["projects"],
        "submission_id":state["orchestration_submission"]["submission_id"],"mode":"dag"
    });
    let endpoint = format!("{path}/build");
    host.post(&endpoint, &build, 409).await;
    assert_eq!(count(&case, "build_authorizations").await, 0);
    assert_eq!(count(&case, "worker_runs").await, 0);
    build["specification_revision"] = revision["revision"].clone();
    let authorized = host.post(&endpoint, &build, 202).await;
    assert_eq!(authorized["specification_revision"], revision["revision"]);
    assert_eq!(host.get(&path).await["permission_mode"], "accept_edits");
    let state = host.get(&spec).await;
    assert!(state.get("requested_build_revision").is_none());
    host.stop().await;
    let host = Host::start(&case).await;
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(case.database())
                .read_only(true),
        )
        .await
        .unwrap();
    let mode: String = sqlx::query_scalar("SELECT mode FROM worker_modes WHERE build_id=?")
        .bind(authorized["build_id"].as_str().unwrap())
        .fetch_one(&db)
        .await
        .unwrap();
    db.close().await;
    assert_eq!(mode, "accept_edits");
    host.stop().await;
}

#[tokio::test]
async fn cancellation_and_concurrent_edit_win_after_tool_acknowledgment() {
    let case = Case::new();
    std::fs::write(case.0.join("orchestration-provider"), "").unwrap();
    case.seed_with_checkouts(false);
    let host = Host::start(&case).await;
    let turns = format!("{MISSION}/turns");
    let spec = format!("{MISSION}/specification");
    save_orchestration_spec(&host, &spec, "33333333-3333-4333-8333-333333333333").await;
    case.hold("cancel");
    let running = host.post(&turns, &turn("cancel"), 202).await;
    case.reached("cancel").await;
    let cancel = json!({"request_id":id(),"expected_turn_id":running["turn_id"]});
    let cancelled = host.post(&format!("{turns}/cancel"), &cancel, 200).await;
    assert_eq!(cancelled["status"], "cancelled");
    assert_eq!(count(&case, "orchestration_submissions").await, 0);

    case.hold("stale");
    let stale = host.post(&turns, &turn("stale"), 202).await;
    case.reached("stale").await;
    let replacement = save(&host, &spec, 1).await;
    case.release("stale");
    completed(&host, MISSION, &stale).await;
    assert_eq!(count(&case, "orchestration_submissions").await, 0);
    assert_eq!(host.get(&spec).await["current"], replacement);
    let fresh = host.post(&turns, &turn("current"), 202).await;
    completed(&host, MISSION, &fresh).await;
    assert_eq!(
        host.get(&spec).await["orchestration_submission"]["revision"],
        2
    );
    save(&host, &spec, 2).await;
    let state = host.get(&spec).await;
    assert!(state["orchestration_submission"].is_null());
    let old = json!({"request_id":id(),"revision":2});
    host.post(&format!("{spec}/approval"), &old, 409).await;
    assert_eq!(count(&case, "build_authorizations").await, 0);
    host.stop().await;
}

async fn reference_turn(host: &Host, turn: &Value, status: &str) -> Value {
    let page = host
        .poll(&format!("{MISSION}/conversation"), |page| {
            page["turns"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["turn_id"] == turn["turn_id"] && item["status"] == status)
        })
        .await;
    page["turns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["turn_id"] == turn["turn_id"])
        .unwrap()
        .clone()
}

#[tokio::test]
async fn first_specify_proposal_is_frozen_once_and_never_approves() {
    let case = Case::new();
    let mission = case.seed_with_checkouts(false);
    let host = Host::start(&case).await;
    let spec = format!("{MISSION}/specification");
    let turns = format!("{MISSION}/turns");
    let source = case.0.join("API/source.txt");
    case.hold("refs-first");
    let request = turn("refs-first");
    let first = host.post(&turns, &request, 202).await;
    case.reached("refs-first").await;
    assert!(host.get(&spec).await["current"].is_null());
    assert_eq!(count(&case, "specify_revision_references").await, 0);
    // The ack is not authority to read the file. Resolve after end_turn.
    std::fs::write(&source, "Frozen exactly.\n").unwrap();
    case.release("refs-first");
    let result = reference_turn(&host, &first, "completed").await;
    let reply = result["assistant_text"].as_str().unwrap();
    assert!(
        reply.contains("Specification revision 1") && reply.contains("source.txt"),
        "{reply}"
    );
    assert!(!reply.contains("Frozen exactly.") && !reply.contains(case.0.to_str().unwrap()));
    let state = host.get(&spec).await;
    assert!(state["approved_revision"].is_null());
    assert_eq!(state["current"]["origin"], "leader");
    assert_eq!(state["current"]["source_turn_id"], first["turn_id"]);
    assert_eq!(
        state["current"]["content"]["markdown"],
        mission["brief"]["objective"]
    );
    let preview = format!("{spec}/revisions/1/references");
    let frozen = host.get(&preview).await;
    assert_eq!(frozen["references"][0]["text"], "Frozen exactly.\n");
    std::fs::remove_file(&source).unwrap();
    assert_eq!(host.post(&turns, &request, 200).await, result);
    assert_eq!(count(&case, "specify_revisions").await, 1);
    assert_eq!(count(&case, "specify_approvals").await, 0);
    let approve = format!("{spec}/approval");
    host.post(&approve, &json!({"request_id":id(),"revision":1}), 200)
        .await;

    let next = host.post(&turns, &turn("refs-replace"), 202).await;
    let reply = reference_turn(&host, &next, "completed").await;
    let reply = reply["assistant_text"].as_str().unwrap();
    assert!(
        reply.contains("Specification revision 2") && reply.contains("plan.md"),
        "{reply}"
    );
    assert!(!reply.contains("Only in preview."));
    let after = host.get(&spec).await;
    assert_eq!(after["approved_revision"], 1);
    assert_eq!(after["current"]["revision"], 2);
    assert_eq!(after["current"]["content"], state["current"]["content"]);
    assert_eq!(host.get(&preview).await, frozen);
    let replacement = host.get(&format!("{spec}/revisions/2/references")).await;
    assert_eq!(replacement["references"][0]["text"], "Only in preview.");
    assert_eq!(count(&case, "specify_revision_references").await, 2);
    assert_eq!(count(&case, "specify_approvals").await, 1);
    assert_eq!(count(&case, "toolkit_build_requests").await, 0);
    assert_eq!(count(&case, "build_authorizations").await, 0);
    assert!(!case.0.join("draft-pass").exists());
    assert!(!case.0.join("API/SPEC.md").exists());
    host.post(&approve, &json!({"request_id":id(),"revision":2}), 200)
        .await;
    host.stop().await;
    let reopened = Host::start(&case).await;
    assert_eq!(reopened.get(&spec).await["approved_revision"], 2);
    assert_eq!(reopened.get(&preview).await, frozen);
    reopened.stop().await;
}

#[tokio::test]
async fn rejected_cancelled_and_racing_references_cannot_publish_or_retarget() {
    let case = Case::new();
    case.seed_with_checkouts(false);
    let host = Host::start(&case).await;
    let turns = format!("{MISSION}/turns");
    let spec = format!("{MISSION}/specification");
    for (label, state) in [
        ("refs-invalid", "completed"),
        ("refs-missing", "completed"),
        ("refs-fail", "failed"),
    ] {
        let submitted = host.post(&turns, &turn(label), 202).await;
        reference_turn(&host, &submitted, state).await;
        assert!(host.get(&spec).await["current"].is_null());
    }
    case.hold("refs-cancel");
    let submitted = host.post(&turns, &turn("refs-cancel"), 202).await;
    case.reached("refs-cancel").await;
    let cancel = json!({"request_id":id(),"expected_turn_id":submitted["turn_id"]});
    let result = host.post(&format!("{turns}/cancel"), &cancel, 200).await;
    assert_eq!(result["status"], "cancelled");
    assert_eq!(count(&case, "specify_revisions").await, 0);

    case.hold("refs-stale");
    let submitted = host.post(&turns, &turn("refs-stale"), 202).await;
    case.reached("refs-stale").await;
    let human = save(&host, &spec, 0).await;
    case.release("refs-stale");
    reference_turn(&host, &submitted, "completed").await;
    assert_eq!(host.get(&spec).await["current"], human);
    assert_eq!(count(&case, "specify_revisions").await, 1);
    assert_eq!(count(&case, "specify_revision_references").await, 0);
    assert_eq!(count(&case, "toolkit_build_requests").await, 0);
    assert!(!case.0.join("draft-pass").exists());
    host.stop().await;
}

#[tokio::test]
async fn missing_specify_code_mode_transport_cannot_publish_a_draft() {
    let case = Case::new();
    case.seed_with_checkouts(false);
    std::fs::write(case.0.join("legacy-specify"), "").unwrap();
    let host = Host::start(&case).await;
    let path = format!("{MISSION}/turns");
    let submitted = host.post(&path, &turn("discussion"), 202).await;
    let turn = reference_turn(&host, &submitted, "failed").await;
    assert_eq!(turn["error_code"], "policy_unsupported");
    assert_eq!(turn["assistant_text"], "");
    assert!(host.get(&format!("{MISSION}/specification")).await["current"].is_null());
    host.stop().await;
}

#[tokio::test]
async fn specify_draft_is_saved_by_the_visible_turn_tool() {
    let case = Case::new();
    case.seed_with_checkouts(false);
    let host = Host::start(&case).await;
    let submitted = host
        .post(&format!("{MISSION}/turns"), &turn("spec-draft"), 202)
        .await;
    let spec = host
        .poll(&format!("{MISSION}/specification"), |v| {
            v["current"]["revision"] == 1
        })
        .await;
    assert_eq!(spec["current"]["source_turn_id"], submitted["turn_id"]);
    assert_eq!(spec["current"]["content"]["markdown"], "Structured draft.");
    host.stop().await;
}

#[tokio::test]
async fn missing_captain_code_mode_transport_cannot_stage_a_proposal() {
    let case = Case::new();
    case.repositories();
    std::fs::write(case.0.join("legacy"), "").unwrap();
    let host = Host::start(&case).await;
    host.post("/v1/projects", &json!({"path":case.0.join("API")}), 201)
        .await;
    let origin = id();
    host.post(
        PLAN,
        &json!({"request_id":origin,"text":"Implement an API change"}),
        202,
    )
    .await;
    let found = |snapshot: &Value| -> Option<Value> {
        snapshot["turns"]
            .as_array()?
            .iter()
            .find(|v| v["request_id"] == origin && v["status"] == "failed")
            .cloned()
    };
    let snapshot = host.poll("/v1/plan", |v| found(v).is_some()).await;
    assert_eq!(found(&snapshot).unwrap()["assistant_text"], "");
    let page = host
        .get(&format!("/v1/mission-proposals?origin_request_id={origin}"))
        .await;
    assert_eq!(page["proposals"], json!([]));
    assert_eq!(count(&case, "toolkit_plan_decisions").await, 0);
    host.stop().await;
}

#[tokio::test]
async fn toolkit_schema_drift_leaves_mission_history_intact() {
    let case = Case::new();
    let original = case.seed_mission();
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(case.database())
                .create_if_missing(true),
        )
        .await
        .unwrap();
    sqlx::raw_sql("CREATE INDEX fixture_drift ON toolkit_build_requests(turn_id)")
        .execute(&db)
        .await
        .unwrap();
    case.rejects("Could not run Host migrations").await;
    assert_eq!(count(&case, "toolkit_build_requests").await, 0);
    assert_eq!(count(&case, "toolkit_plan_decisions").await, 0);
    sqlx::raw_sql("DROP INDEX fixture_drift")
        .execute(&db)
        .await
        .unwrap();
    db.close().await;
    let host = case.start().await;
    assert_eq!(host.get(MISSION).await, original);
    host.stop().await;
}

#[tokio::test]
#[ignore = "uses one live Pi Specify turn with a configured provider"]
async fn stock_pi_proposes_one_specify_reference() {
    let model = std::env::var("SAKTI_LIVE_PI_MODEL").expect("exact advertised Pi model ID");
    let case = Case::new();
    let mission = case.seed_with_checkouts(false);
    let project = &mission["projects"][0];
    let commit = support::git(
        &case.0.join(project["name"].as_str().unwrap()),
        &["rev-parse", "HEAD"],
    );
    let args = json!({"references":[{
        "id":"reference","source":{"kind":"project","project_id":project["project_id"],"path":"source.txt"},
        "purpose":"acceptance_criteria","audience_project_ids":[],"input":{"kind":"git","commit":commit}
    }]});
    let host = Host::live_pi(&case, &model).await;
    let probe = host.post("/v1/agents/pi/probe", &Value::Null, 200).await;
    assert_eq!(probe["status"], "ready", "{probe}");
    let submitted = host.post(&format!("{MISSION}/turns"), &json!({
        "request_id":id(),"selection":{"profile_id":null,"configuration":{
            "agent_id":"pi","model":model,"options":{"thought_level":"off"}
        }},
        "text":format!("Use Code Mode to call specify.propose once with these exact arguments: {args}. Reply only after its result. Do not request Build approval.")
    }), 202).await;
    let observed = tokio::time::timeout(std::time::Duration::from_secs(195), async {
        loop {
            let page = host.get(&format!("{MISSION}/conversation")).await;
            let result = page["turns"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["turn_id"] == submitted["turn_id"]);
            if let Some(turn) = result
                && matches!(turn["status"].as_str(), Some("completed" | "failed"))
            {
                break turn.clone();
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
    })
    .await;
    for event in host.reference_call_events() {
        eprintln!("{event}");
    }
    let result = observed.expect("Specify did not settle");
    assert_eq!(result["status"], "completed", "{result}");
    let spec = host.get(&format!("{MISSION}/specification")).await;
    assert!(spec["approved_revision"].is_null());
    assert_eq!(spec["current"]["revision"], 1, "{result}");
    assert_eq!(spec["current"]["source_turn_id"], submitted["turn_id"]);
    let pinned = host
        .get(&format!("{MISSION}/specification/revisions/1/references"))
        .await;
    assert_eq!(pinned["references"][0]["text"], project["name"]);
    assert_eq!(pinned["references"].as_array().unwrap().len(), 1);
    host.stop().await;
}

// Opt-in: one real paid Plan turn on a disposable fixture. Never infer
// success from a textual answer alone.
#[tokio::test]
#[ignore = "requires installed Pi and a configured provider key"]
async fn stock_pi_stages_create_mission_through_scoped_mcp() {
    let model = std::env::var("SAKTI_LIVE_PI_MODEL").expect("exact advertised Pi model ID");
    let case = Case::new();
    case.repositories();
    let host = Host::live_pi(&case, &model).await;
    let project = host
        .post("/v1/projects", &json!({"path":case.0.join("API")}), 201)
        .await;
    let origin = id();
    let args = json!({"brief":{"title":"Scoped API draft","objective":"Document API behavior.",
        "constraints":[],"acceptance_criteria":["One example."],"exploration_ids":[]},
        "projects":[{"project_id":project["project_id"],"base_branch":"refs/heads/main"}],
        "leader_selection":null});
    host.post(PLAN,&json!({"request_id":origin,"text":format!(
        "Use Code Mode to call mission.propose once with exactly these arguments: {args}. Then briefly confirm staging only. Never approve or use another tool.")}),202).await;
    tokio::time::timeout(std::time::Duration::from_secs(200), async {
        loop {
            let plan = host.get("/v1/plan").await;
            let status = &plan["turns"][0]["status"];
            if status != "running" {
                assert_eq!(status, "completed");
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
    })
    .await
    .unwrap();
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(case.database())
                .read_only(true),
        )
        .await
        .unwrap();
    let raw: String =
        sqlx::query_scalar("SELECT proposal FROM toolkit_plan_decisions WHERE request_id=?")
            .bind(&origin)
            .fetch_one(&db)
            .await
            .expect("no negotiated MCP create_mission capture");
    db.close().await;
    assert_eq!(serde_json::from_str::<Value>(&raw).unwrap(), args);
    let url = format!("/v1/mission-proposals?origin_request_id={origin}");
    let proposals = host.poll(&url, |v| v["proposals"][0].is_object()).await;
    assert_eq!(proposals["proposals"][0]["status"], "draft");
    assert_eq!(count(&case, "mission_approvals").await, 0);
    host.stop().await;
}

#[tokio::test]
#[ignore = "requires installed Pi and an authorized declarative Pi profile"]
async fn stock_pi_resumes_plan_with_saved_profile_after_host_restart() {
    let model = std::env::var("SAKTI_LIVE_PI_MODEL").expect("exact advertised Pi model ID");
    let case = Case::new();
    let host = Host::live_pi(&case, &model).await;
    let marker = id();
    let first = send_plan(
        &host,
        &format!("Remember this exact marker: {marker}. Reply only ACK and do not invoke tools."),
    )
    .await;
    assert_eq!(first["status"], "completed", "{first:#}");
    assert!(!first["assistant_text"].as_str().unwrap().contains(&marker));
    assert_eq!(count(&case, "plan_native_checkpoints").await, 0);
    host.stop().await;

    let host = Host::live_pi(&case, &model).await;
    let resumed = send_plan(
        &host,
        "Return only the exact marker I asked you to remember. Do not invoke tools.",
    )
    .await;
    assert_eq!(resumed["status"], "completed", "{resumed:#}");
    assert!(
        resumed["assistant_text"]
            .as_str()
            .unwrap()
            .contains(&marker)
    );
    assert_eq!(count(&case, "plan_native_checkpoints").await, 0);
    host.stop().await;
}

#[tokio::test]
#[ignore = "uses the active Vibe keyring login and sends two paid model prompts"]
async fn stock_vibe_resumes_plan_with_keyring_after_host_restart() {
    let executable = std::path::PathBuf::from(
        std::env::var_os("SAKTI_LIVE_VIBE_ACP").expect("absolute path to the Vibe ACP executable"),
    );
    let case = Case::new();
    let host = Host::live_vibe(&case, &executable).await;
    let marker = id();
    let first = send_plan(
        &host,
        &format!("Remember this exact marker: {marker}. Reply only ACK and do not invoke tools."),
    )
    .await;
    assert_eq!(first["status"], "completed", "{first}");
    assert!(!first["assistant_text"].as_str().unwrap().contains(&marker));
    host.stop().await;

    let host = Host::live_vibe(&case, &executable).await;
    let resumed = send_plan(
        &host,
        "Return only the exact marker I asked you to remember. Do not invoke tools.",
    )
    .await;
    assert_eq!(resumed["status"], "completed", "{resumed}");
    assert!(
        resumed["assistant_text"]
            .as_str()
            .unwrap()
            .contains(&marker)
    );
    assert_eq!(count(&case, "plan_native_checkpoints").await, 0);
    host.stop().await;
}

async fn send_plan(host: &Host, text: &str) -> Value {
    let request = id();
    host.post(PLAN, &json!({"request_id":request,"text": text}), 202)
        .await;
    tokio::time::timeout(std::time::Duration::from_secs(200), async {
        loop {
            let plan = host.get("/v1/plan").await;
            if let Some(turn) = plan["turns"]
                .as_array()
                .unwrap()
                .iter()
                .find(|turn| turn["request_id"] == request && turn["status"] != "running")
            {
                return turn.clone();
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
    })
    .await
    .unwrap()
}
