//! Real Host, SQLite, Pi driver and workspace API. The executable under test
//! is unmodified; only the external model process is a controlled wire peer.
#[allow(dead_code)]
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
use std::{fs, os::unix::fs::PermissionsExt};
use support::{Case, MISSION, id};

const LIST: &str = "/v1/workspace/recovery";
const RESUME: &str = "/v1/workspace/recovery/resume-all";

async fn setup() -> (Case, Value) {
    let case = Case::new();
    let mission = case.seed_with_checkouts(false);
    let python = fs::read_link(case.0.join("python3")).unwrap();
    let peer = case.0.join("onboarding-pi-peer"); // shared Host launcher override
    fs::write(
        &peer,
        format!(
            "#!{}\n{}",
            python.display(),
            include_str!("leader_continuity_fixtures/pi.py")
        ),
    )
    .unwrap();
    fs::set_permissions(&peer, fs::Permissions::from_mode(0o700)).unwrap();
    let dir = case.0.join(".pi/agent");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("models.json"),
        json!({"providers":{"fixture":{
        "baseUrl":"http://127.0.0.1:1/v1","api":"openai-completions","apiKey":"local-fixture",
        "models":[{"id":"a","name":"a"},{"id":"b","name":"b"}]}}})
        .to_string(),
    )
    .unwrap();
    // This fixture's immutable initial selection is also the graph owner.
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(case.database())
                .create_if_missing(true),
        )
        .await
        .unwrap();
    sqlx::query("UPDATE mission_approvals SET selection_json=?")
        .bind(
            json!({"profile_id":null,
            "configuration":{"agent_id":"pi","model":"fixture/a","options":{}}})
            .to_string(),
        )
        .execute(&db)
        .await
        .unwrap();
    db.close().await;
    (case, mission)
}
fn rows(case: &Case) -> Vec<Value> {
    fs::read_to_string(case.0.join("leader-wire.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}
async fn ready(case: &Case) -> Host {
    let h = Host::start(case).await;
    assert_eq!(
        h.post("/v1/agents/pi/probe", &Value::Null, 200).await["status"],
        "ready"
    );
    h
}
async fn chat(host: &Host, text: &str, model: &str, status: &str) -> Value {
    let body = json!({"request_id":id(),"text":text,"selection":{"profile_id":null,
        "configuration":{"agent_id":"pi","model":format!("fixture/{model}"),"options":{}}}});
    let t = host.post(&format!("{MISSION}/turns"), &body, 202).await;
    let conv = host
        .poll(&format!("{MISSION}/conversation"), |v| {
            v["turns"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["turn_id"] == t["turn_id"] && row["status"] == status)
        })
        .await;
    conv["turns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["turn_id"] == t["turn_id"])
        .unwrap()
        .clone()
}
fn req(m: &Value, t: &Value) -> Value {
    json!({"request_id":id(),"items":[{"scope":"leader","mission_id":m["mission_id"],"attempt_id":t["turn_id"]}]})
}
#[tokio::test]
async fn model_switch_and_restart_preserve_authorized_history_without_repeating_standing_text() {
    let (case, m) = setup().await;
    let h = ready(&case).await;
    chat(&h, "Keep the green status light.", "a", "completed").await;
    chat(&h, "What color?", "a", "completed").await;
    let before = rows(&case);
    assert_eq!(before.len(), 2);
    assert_eq!(before[0]["id"], before[1]["id"]);
    assert_eq!(before[1]["message"], "What color?");
    h.stop().await;
    let h = ready(&case).await;
    chat(&h, "Use one status light.", "b", "completed").await;
    chat(&h, "Return to the original model.", "a", "completed").await;
    let seen = rows(&case);
    assert_eq!(seen.len(), 4);
    assert_ne!(seen[0]["id"], seen[2]["id"]);
    assert_ne!(seen[0]["id"], seen[3]["id"]);
    assert!(
        seen[3]["message"]
            .as_str()
            .unwrap()
            .contains("Use one status light.")
    );
    assert!(
        seen[3]["message"]
            .as_str()
            .unwrap()
            .contains("Keep the green status light.")
    );
    assert!(seen.iter().all(|p| p["cwd"] == seen[0]["cwd"]));
    assert_eq!(
        h.get(&format!("{MISSION}/conversation")).await["conversation_id"],
        m["conversation_id"]
    );
    h.stop().await;
}
#[tokio::test]
async fn recovery_replays_exact_receipt_but_not_prompt_and_never_retries_ambiguous_effects() {
    let (case, m) = setup().await;
    let h = ready(&case).await;
    chat(&h, "Keep the approved scope.", "a", "completed").await;
    fs::write(case.0.join("before-offer"), "").unwrap();
    let t = chat(&h, "Explain the next step.", "a", "failed").await;
    let b = req(&m, &t);
    h.poll(LIST, |v| {
        v["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["attempt_id"] == t["turn_id"] && r["state"] == "resumable")
    })
    .await;
    h.stop().await;
    fs::remove_file(case.0.join("before-offer")).unwrap();
    let h = ready(&case).await;
    assert_eq!(rows(&case).len(), 1);
    let overlap = req(&m, &t);
    let (a, other) = tokio::join!(h.post(RESUME, &b, 200), h.post(RESUME, &overlap, 200));
    let outcomes = [
        a["results"][0]["outcome"].as_str().unwrap(),
        other["results"][0]["outcome"].as_str().unwrap(),
    ];
    assert!(outcomes.contains(&"resumed") && outcomes.contains(&"stale"));
    assert_eq!(a, h.post(RESUME, &b, 200).await);
    h.poll(&format!("{MISSION}/conversation"), |v| {
        v["turns"].as_array().unwrap().last().is_some_and(|r| {
            r["user_text"] == "Explain the next step." && r["status"] == "completed"
        })
    })
    .await;
    assert_eq!(rows(&case).len(), 2);
    assert_eq!(rows(&case)[1]["message"], "Explain the next step.");
    fs::write(case.0.join("after-offer"), "").unwrap();
    let partial = chat(&h, "Offered exactly once.", "a", "failed").await;
    let request = req(&m, &partial);
    assert_eq!(
        h.post(RESUME, &request, 200).await["results"][0]["outcome"],
        "blocked"
    );
    assert_eq!(rows(&case).len(), 3);
    h.stop().await;
}
#[tokio::test]
async fn stale_revision_and_unresolved_approvals_never_dispatch_or_move_receipts() {
    let (case, m) = setup().await;
    let h = ready(&case).await;
    fs::write(case.0.join("before-offer"), "").unwrap();
    let t = chat(&h, "Review these changes.", "a", "failed").await;
    let target = req(&m, &t);
    let c = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(case.database())
                .create_if_missing(true),
        )
        .await
        .unwrap();
    let approval = id();
    sqlx::query("INSERT INTO codemode_pending_approvals(approval_id,scope,conversation_id,turn_id,script_id,tool_name,title,summary,
        can_switch_mode,status,created_ms) VALUES (?1,'specify',?2,?3,'fixture','write','Write','Already pending',0,'pending',0)")
        .bind(&approval)
        .bind(m["conversation_id"].as_str().unwrap())
        .bind(t["turn_id"].as_str().unwrap())
        .execute(&c)
        .await
        .unwrap();
    assert_eq!(
        h.post(RESUME, &target, 200).await["results"][0]["outcome"],
        "blocked"
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT status FROM codemode_pending_approvals WHERE approval_id=?",
        )
        .bind(&approval)
        .fetch_one(&c)
        .await
        .unwrap(),
        "pending"
    );
    // Resolve the fixture card explicitly, not through workspace recovery.
    sqlx::query("UPDATE codemode_pending_approvals SET status='denied' WHERE approval_id=?")
        .bind(&approval)
        .execute(&c)
        .await
        .unwrap();
    c.close().await;
    let spec = format!("{MISSION}/specification");
    h.request(
        Method::PUT,
        &spec,
        &json!({"request_id":id(),"expected_revision":0,
        "content":{"markdown":"New revision","projects":[]}}),
        201,
    )
    .await;
    let t2 = chat(&h, "New revision boundary.", "a", "failed").await;
    h.request(
        Method::PUT,
        &spec,
        &json!({"request_id":id(),"expected_revision":1,
        "content":{"markdown":"Another revision","projects":[]}}),
        201,
    )
    .await;
    let stale = h.post(RESUME, &req(&m, &t2), 200).await;
    assert_eq!(stale["results"][0]["outcome"], "blocked");
    assert!(
        stale["results"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("phase")
    );
    assert!(rows(&case).is_empty());
    h.stop().await;
}

#[tokio::test]
async fn specify_build_in_review_and_done_share_chat_not_old_authority() {
    let (case, m) = setup().await;
    let h = ready(&case).await;
    let spec_turn = chat(&h, "Keep the approved scope.", "a", "completed").await;
    let spec = format!("{MISSION}/specification");
    h.request(
        Method::PUT,
        &spec,
        &json!({"request_id":id(),"expected_revision":0,
        "content":{"markdown":"Reviewed implementation","projects":[]}}),
        201,
    )
    .await;
    h.post(
        &format!("{spec}/approval"),
        &json!({"request_id":id(),"revision":1}),
        200,
    )
    .await;
    let preview = h.get(&format!("{MISSION}/build-preview")).await;
    let build = format!("{MISSION}/build");
    let b = h
        .post(
            &build,
            &json!({"request_id":id(),"specification_revision":1,"projects":preview["projects"]}),
            202,
        )
        .await;
    h.poll(&build, |v| v["status"] == "ready").await;
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(case.database())
                .create_if_missing(true),
        )
        .await
        .unwrap();
    let bid = b["build_id"].as_str().unwrap();
    sqlx::query(
        "INSERT OR IGNORE INTO lifecycle_state(build_id,phase,round,version) VALUES(?,'build',1,1)",
    )
    .bind(bid)
    .execute(&db)
    .await
    .unwrap();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let settled: i64 = sqlx::query_scalar(
            "SELECT NOT EXISTS(SELECT 1 FROM slice_generations WHERE state='planning')
             AND NOT EXISTS(SELECT 1 FROM specify_turns WHERE state IN ('queued','running'))",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        if settled != 0 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out: graph settled"
        );
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    let build_turn = chat(&h, "Discuss the active Build.", "a", "completed").await;

    // The lifecycle fixture owns phase advancement, not the Leader. Pause the
    // Host between transitions; keep the real Build and its immutable pins.
    h.stop().await;
    assert_eq!(
        sqlx::query("UPDATE lifecycle_state SET phase='in_review',review_id=?,version=version+1 WHERE build_id=?")
            .bind(id())
            .bind(bid)
            .execute(&db)
            .await
            .unwrap()
            .rows_affected(),
        1
    );
    let h = ready(&case).await;
    let review_turn = chat(&h, "Review the frozen work.", "a", "completed").await;
    h.stop().await;
    assert_eq!(
        sqlx::query("UPDATE lifecycle_state SET phase='done',version=version+1 WHERE build_id=?")
            .bind(bid)
            .execute(&db)
            .await
            .unwrap()
            .rows_affected(),
        1
    );
    let h = ready(&case).await;
    let done = chat(&h, "Try a write in Done.", "a", "completed").await;
    let conversation = h.get(&format!("{MISSION}/conversation")).await;
    assert_eq!(conversation["conversation_id"], m["conversation_id"]);
    let mut scopes = std::collections::BTreeSet::new();
    for (t, phase) in [
        (&spec_turn, "specify"),
        (&build_turn, "build"),
        (&review_turn, "in_review"),
        (&done, "done"),
    ] {
        assert!(
            conversation["turns"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["turn_id"] == t["turn_id"])
        );
        let input: String =
            sqlx::query_scalar("SELECT seal FROM leader_session_turns WHERE turn_id=?")
                .bind(t["turn_id"].as_str().unwrap())
                .fetch_one(&db)
                .await
                .unwrap();
        let s: Value = serde_json::from_str(&input).unwrap();
        assert_eq!(s["position"]["conversation_id"], m["conversation_id"]);
        assert_eq!(s["stamp"]["delivery_phase"], phase);
        assert!(
            scopes.insert(
                s["position"]["authority_revision"]
                    .as_str()
                    .unwrap()
                    .to_string()
            )
        );
    }
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT phase FROM lifecycle_state WHERE build_id=?")
            .bind(bid)
            .fetch_one(&db)
            .await
            .unwrap(),
        "done"
    );
    assert_eq!(
        sqlx::query_scalar::<_, u32>(
            "SELECT count(*) FROM codemode_runs WHERE turn_id=? AND status='completed'",
        )
        .bind(done["turn_id"].as_str().unwrap())
        .fetch_one(&db)
        .await
        .unwrap(),
        1
    );
    db.close().await;
    h.stop().await;
}

// The Codex Leader path is classified from durable Host records, not from a Pi
// pre-offer witness. These tests own the Leader side only: the Codex adapter's
// same-turn checkpoint replacement is covered by its own continuity suite.
async fn pool(case: &Case) -> reylo::sqlx::SqlitePool {
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(case.database())
                .create_if_missing(true),
        )
        .await
        .unwrap()
}

fn codex() -> sakti_protocol::AgentSelection {
    sakti_protocol::AgentSelection {
        configuration: sakti_protocol::AgentConfiguration {
            agent_id: "codex".into(),
            model: Some("fixture-codex".into()),
            options: Default::default(),
        },
        profile_id: None,
    }
}

fn install_codex(case: &Case) {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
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
    let token = format!(
        "fixture.{}.fixture",
        URL_SAFE_NO_PAD.encode(
            serde_json::to_vec(&json!({"exp":4102444800_i64,
                "https://api.openai.com/auth":{"chatgpt_account_id":"ws","chatgpt_user_id":"usr"}}))
            .unwrap()
        )
    );
    let dir = case.0.join(".codex");
    fs::create_dir_all(&dir).unwrap();
    let auth = dir.join("auth.json");
    fs::write(
        &auth,
        json!({"auth_mode":"chatgpt","tokens":{"account_id":"ws","access_token":token,"id_token":token}})
            .to_string(),
    )
    .unwrap();
    fs::set_permissions(auth, fs::Permissions::from_mode(0o600)).unwrap();
}

// Mark the terminal attempt as a Codex one with exactly the durable facts the
// adapter would leave: no pre-offer witness, one dispatch record.
async fn as_codex(case: &Case, turn: &Value, dispatch: &str, reply: &str) {
    let selection = serde_json::to_string(&codex()).unwrap();
    let id = turn["turn_id"].as_str().unwrap();
    let db = pool(case).await;
    sqlx::query(
        "UPDATE specify_turns SET selection=?1,dispatch_evidence=?2,reply=?3 WHERE turn_id=?4",
    )
    .bind(&selection)
    .bind(dispatch)
    .bind(reply)
    .bind(id)
    .execute(&db)
    .await
    .unwrap();
    let raw: String = sqlx::query_scalar("SELECT seal FROM leader_session_turns WHERE turn_id=?")
        .bind(id)
        .fetch_one(&db)
        .await
        .unwrap();
    let mut seal: Value = serde_json::from_str(&raw).unwrap();
    seal["selection"] = serde_json::from_str(&selection).unwrap();
    sqlx::query("UPDATE leader_session_turns SET seal=?,witness=NULL WHERE turn_id=?")
        .bind(seal.to_string())
        .bind(id)
        .execute(&db)
        .await
        .unwrap();
    db.close().await;
}

async fn successors(case: &Case, prior: &str) -> Vec<(String, String)> {
    let db = pool(case).await;
    let rows = sqlx::query_as(
        "SELECT s.successor,t.prompt FROM leader_recovery_successors s
         JOIN specify_turns t ON t.turn_id=s.successor WHERE s.prior=?",
    )
    .bind(prior)
    .fetch_all(&db)
    .await
    .unwrap();
    db.close().await;
    rows
}

async fn source(case: &Case, turn: &str) -> (String, String) {
    let db = pool(case).await;
    let row = sqlx::query_as(
        "SELECT json_extract(payload,'$.source'),json_extract(payload,'$.leader_request')
         FROM specify_operations WHERE request_id=? AND kind='turn'",
    )
    .bind(turn)
    .fetch_one(&db)
    .await
    .unwrap();
    db.close().await;
    row
}

#[tokio::test]
async fn codex_resume_all_continues_a_possibly_offered_turn_without_replaying_it() {
    let (case, m) = setup().await;
    install_codex(&case);
    let h = ready(&case).await;
    assert_eq!(
        h.post("/v1/agents/codex/probe", &Value::Null, 200).await["status"],
        "ready"
    );
    chat(&h, "Keep the approved scope.", "a", "completed").await;
    fs::write(case.0.join("before-offer"), "").unwrap();
    let t = chat(&h, "Explain the next step.", "a", "failed").await;
    h.stop().await;
    fs::remove_file(case.0.join("before-offer")).unwrap();
    // A recorded effect from the possibly offered attempt. Recovery must carry
    // it forward and never repeat or erase it.
    as_codex(&case, &t, "dispatched", "Partial plan").await;
    let db = pool(&case).await;
    sqlx::query("INSERT INTO codemode_runs(script_id,scope,conversation_id,turn_id,ordinal,code,line_count,status,started_ms)
        VALUES ('old-run','specify',?1,?2,1,'return 1',0,'interrupted',0)")
        .bind(m["conversation_id"].as_str().unwrap())
        .bind(t["turn_id"].as_str().unwrap())
        .execute(&db)
        .await
        .unwrap();
    db.close().await;
    let h = ready(&case).await;
    let request = req(&m, &t);
    h.poll(LIST, |v| {
        v["items"].as_array().unwrap().iter().any(|r| {
            r["attempt_id"] == t["turn_id"] && r["state"] == "resumable" && r["reason"].is_null()
        })
    })
    .await;
    let resumed = h.post(RESUME, &request, 200).await;
    assert_eq!(resumed["results"][0]["outcome"], "resumed");
    // A duplicate click serves the same receipt and never claims twice.
    assert_eq!(resumed, h.post(RESUME, &request, 200).await);
    let rows = successors(&case, t["turn_id"].as_str().unwrap()).await;
    assert_eq!(rows.len(), 1);
    let (next, prompt) = &rows[0];
    assert_ne!(*prompt, "Explain the next step.");
    assert!(prompt.starts_with("Continue the interrupted Leader objective"));
    assert!(prompt.contains("Explain the next step."));
    let (kind, payload) = source(&case, next).await;
    assert_eq!(kind, "recovery");
    assert!(payload.contains("\"continuation\":true"), "{payload}");
    // The old turn and its recorded effect stay exactly as they were.
    let db = pool(&case).await;
    let old: (String, String) =
        sqlx::query_as("SELECT prompt,reply FROM specify_turns WHERE turn_id=?")
            .bind(t["turn_id"].as_str().unwrap())
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(
        old,
        ("Explain the next step.".into(), "Partial plan".into())
    );
    assert_eq!(
        sqlx::query_scalar::<_, u32>(
            "SELECT count(*) FROM codemode_runs WHERE turn_id=? AND status='interrupted'",
        )
        .bind(t["turn_id"].as_str().unwrap())
        .fetch_one(&db)
        .await
        .unwrap(),
        1
    );
    db.close().await;
    h.stop().await;
}

#[tokio::test]
async fn codex_resume_all_replays_only_a_recorded_non_dispatch() {
    let (case, m) = setup().await;
    install_codex(&case);
    let h = ready(&case).await;
    assert_eq!(
        h.post("/v1/agents/codex/probe", &Value::Null, 200).await["status"],
        "ready"
    );
    chat(&h, "Keep the approved scope.", "a", "completed").await;
    fs::write(case.0.join("before-offer"), "").unwrap();
    let t = chat(&h, "Explain the next step.", "a", "failed").await;
    h.stop().await;
    fs::remove_file(case.0.join("before-offer")).unwrap();
    as_codex(&case, &t, "not_dispatched", "").await;
    let h = ready(&case).await;
    let request = req(&m, &t);
    h.poll(LIST, |v| {
        v["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["attempt_id"] == t["turn_id"] && r["state"] == "resumable")
    })
    .await;
    assert_eq!(
        h.post(RESUME, &request, 200).await["results"][0]["outcome"],
        "resumed"
    );
    let rows = successors(&case, t["turn_id"].as_str().unwrap()).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1, "Explain the next step.");
    let (kind, payload) = source(&case, &rows[0].0).await;
    assert_eq!(kind, "recovery");
    assert!(!payload.contains("continuation"), "{payload}");
    h.stop().await;
}

#[tokio::test]
async fn codex_resume_all_fences_unresolved_effects_and_concurrent_claims() {
    let (case, m) = setup().await;
    install_codex(&case);
    let h = ready(&case).await;
    assert_eq!(
        h.post("/v1/agents/codex/probe", &Value::Null, 200).await["status"],
        "ready"
    );
    fs::write(case.0.join("before-offer"), "").unwrap();
    let t = chat(&h, "Review these changes.", "a", "failed").await;
    h.stop().await;
    fs::remove_file(case.0.join("before-offer")).unwrap();
    as_codex(&case, &t, "dispatched", "").await;
    let h = ready(&case).await;
    let db = pool(&case).await;
    let approval = id();
    sqlx::query("INSERT INTO codemode_pending_approvals(approval_id,scope,conversation_id,turn_id,script_id,tool_name,title,summary,
        can_switch_mode,status,created_ms) VALUES (?1,'specify',?2,?3,'fixture','write','Write','Unresolved',0,'pending',0)")
        .bind(&approval)
        .bind(m["conversation_id"].as_str().unwrap())
        .bind(t["turn_id"].as_str().unwrap())
        .execute(&db)
        .await
        .unwrap();
    let blocked = h.post(RESUME, &req(&m, &t), 200).await;
    assert_eq!(blocked["results"][0]["outcome"], "blocked");
    assert!(
        blocked["results"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("unresolved")
    );
    assert!(
        successors(&case, t["turn_id"].as_str().unwrap())
            .await
            .is_empty()
    );
    // The unresolved decision stays visible and is never auto-approved.
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT status FROM codemode_pending_approvals WHERE approval_id=?",
        )
        .bind(&approval)
        .fetch_one(&db)
        .await
        .unwrap(),
        "pending"
    );
    sqlx::query("UPDATE codemode_pending_approvals SET status='interrupted' WHERE approval_id=?")
        .bind(&approval)
        .execute(&db)
        .await
        .unwrap();
    db.close().await;
    // Once the decision is resolved history, concurrent clicks still claim one
    // successor and serve one receipt.
    let (first, second) = (req(&m, &t), req(&m, &t));
    let (a, b) = tokio::join!(h.post(RESUME, &first, 200), h.post(RESUME, &second, 200));
    let outcomes = [
        a["results"][0]["outcome"].as_str().unwrap(),
        b["results"][0]["outcome"].as_str().unwrap(),
    ];
    assert!(outcomes.contains(&"resumed") && outcomes.contains(&"stale"));
    assert_eq!(
        successors(&case, t["turn_id"].as_str().unwrap())
            .await
            .len(),
        1
    );
    h.stop().await;
}
