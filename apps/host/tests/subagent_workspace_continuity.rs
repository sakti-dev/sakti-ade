//! Black-box child recovery, including credential-free Pi RPC and a real helper.
//! The fixture never creates a witness or changes a receipt/attempt in SQLite.
#[allow(dead_code)]
mod agent_toolkits_fixtures;
#[allow(dead_code)]
mod support;
use agent_toolkits_fixtures::Host;
use reylo::sqlx::{
    self, SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt};
use support::{Case, id};

const LIST: &str = "/v1/workspace/recovery";
const RESUME: &str = "/v1/workspace/recovery/resume-all";
fn prepare(c: &Case, preset: &str, ready: bool) {
    let peer = c.0.join("onboarding-pi-peer");
    fs::write(
        &peer,
        format!(
            "#!{}\n{}",
            fs::read_link(c.0.join("python3")).unwrap().display(),
            include_str!("subagent_workspace_continuity_fixtures/pi.py")
        ),
    )
    .unwrap();
    fs::set_permissions(peer, fs::Permissions::from_mode(0o700)).unwrap();
    let dir = c.0.join(".pi/agent");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("models.json"),
        json!({"providers":{"local":{"baseUrl":"http://127.0.0.1:1/v1",
        "api":"openai-completions","apiKey":"fixture-only","models":[{"id":"a","name":"A"}]}}})
        .to_string(),
    )
    .unwrap();
    fs::write(c.0.join("preset"), preset).unwrap();
    if !ready {
        fs::write(c.0.join("withhold-ready"), "").unwrap();
    }
}
async fn start(c: &Case) -> Host {
    let h = Host::start(c).await;
    assert_eq!(
        h.post("/v1/agents/pi/probe", &Value::Null, 200).await["status"],
        "ready"
    );
    h.post("/v1/plan/turns",&json!({"request_id":id(),"text":"consult the child","project_ids":[],
        "agent_selection":{"profile_id":null,"configuration":{"agent_id":"pi","model":"local/a","options":{}}}}),202).await;
    h
}
async fn target(h: &Host) -> Value {
    let r = h
        .poll(LIST, |v| {
            v["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["scope"] == "subagent" && i["state"] == "resumable")
        })
        .await;
    let row = r["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["scope"] == "subagent")
        .unwrap();
    json!({"scope":"subagent","mission_id":row["mission_id"],"attempt_id":row["attempt_id"]})
}
async fn db(c: &Case) -> SqlitePool {
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(c.database())
                .read_only(true),
        )
        .await
        .unwrap()
}
async fn exact(preset: &str) {
    let c = Case::new();
    prepare(&c, preset, false);
    let h = start(&c).await;
    let t = target(&h).await;
    let body = json!({"request_id":id(),"items":[t]});
    let other = json!({"request_id":id(),"items":[t]});
    assert!(!c.0.join("offered").exists(), "discovery is read-only");
    fs::remove_file(c.0.join("withhold-ready")).unwrap();
    let (ra, rb) = tokio::join!(h.post(RESUME, &body, 200), h.post(RESUME, &other, 200));
    let mut outcomes = [
        ra["results"][0]["outcome"].as_str().unwrap(),
        rb["results"][0]["outcome"].as_str().unwrap(),
    ];
    outcomes.sort();
    assert_eq!(outcomes, ["resumed", "stale"]);
    h.poll("/v1/plan", |v| {
        v["turns"][0]["assistant_text"] == "child delivered"
    })
    .await;
    let child = t["mission_id"].as_str().unwrap();
    assert_ne!(t["mission_id"], t["attempt_id"]);
    let offers = fs::read_to_string(c.0.join("offered")).unwrap();
    assert_eq!(offers.lines().count(), 1);
    assert!(offers.contains(&format!("subagent-{child}")));
    let delivered = fs::read_to_string(c.0.join("parent-receipts")).unwrap();
    assert_eq!(delivered.lines().count(), 1);
    assert!(delivered.contains(child));
    let pool = db(&c).await;
    let (count, ordinal, reply, rows, cp): (i64, i64, String, i64, i64) = sqlx::query_as(
        "SELECT count(*),parent_ordinal,reply,(SELECT count(*) FROM subagent_attempts WHERE child_id=?1),
         (SELECT count(*) FROM subagent_attempts WHERE child_id=?1 AND prior IS NOT NULL AND checkpoint IS NOT NULL)
         FROM subagent_runs WHERE id=?1 AND status='completed' AND result_json IS NOT NULL",
    )
    .bind(child)
    .fetch_one(&pool)
    .await
    .unwrap();
    pool.close().await;
    assert_eq!((count, rows, cp), (1, 2, 1));
    assert!(ordinal > 0);
    assert_eq!(reply, "checked once");
    h.stop().await;
    let h = Host::start(&c).await;
    assert_eq!(h.post(RESUME, &body, 200).await, ra);
    assert_eq!(h.post(RESUME, &other, 200).await, rb);
    assert!(
        h.get(LIST).await["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["scope"] != "subagent")
    );
    assert_eq!(offers, fs::read_to_string(c.0.join("offered")).unwrap());
    h.stop().await;
}
#[tokio::test]
async fn general_lost_response_and_overlapping_clicks_keep_one_parent_result() {
    exact("general").await;
}
#[tokio::test]
async fn explore_same_logical_assignment_fresh_grant() {
    exact("explore").await;
}
#[tokio::test]
async fn changed_registered_set_invalidates_parent_before_claim() {
    let c = Case::new();
    c.repositories();
    prepare(&c, "general", false);
    let h = start(&c).await;
    let t = target(&h).await;
    h.post("/v1/projects", &json!({"path":c.0.join("API")}), 201)
        .await;
    let r = h
        .post(RESUME, &json!({"request_id":id(),"items":[t]}), 200)
        .await;
    assert_eq!(r["results"][0]["outcome"], "stale");
    assert!(!c.0.join("offered").exists());
    h.stop().await;
}
#[tokio::test]
async fn parent_stop_excludes_waiting_child_after_restart() {
    let c = Case::new();
    prepare(&c, "general", false);
    let h = start(&c).await;
    let t = target(&h).await;
    h.stop().await;
    let h = Host::start(&c).await;
    let result = h
        .post(RESUME, &json!({"request_id":id(),"items":[t]}), 200)
        .await;
    assert_ne!(result["results"][0]["outcome"], "resumed");
    assert!(!c.0.join("offered").exists());
    h.stop().await;
}
#[tokio::test]
async fn accepted_partial_never_becomes_evidence_for_another_offer() {
    let c = Case::new();
    prepare(&c, "general", true);
    fs::write(c.0.join("uncertain"), "").unwrap();
    let h = start(&c).await;
    h.poll("/v1/plan", |v| v["turns"][0]["status"] == "completed")
        .await;
    let pool = db(&c).await;
    let (child, op, record, partial, finalized, report): (
        String,
        String,
        String,
        String,
        bool,
        Option<String>,
    ) = sqlx::query_as(
        "SELECT x.child_id,x.attempt_id,x.state,x.reply,s.result_json IS NOT NULL,x.final_report FROM subagent_attempts x JOIN subagent_runs s ON x.child_id=s.id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    pool.close().await;
    assert_eq!(record, "ambiguous");
    assert_eq!(partial, "partial only");
    assert!(!finalized);
    // A provider failure after partial prose is never a final report.
    assert_eq!(report, None);
    assert!(!c.0.join("parent-receipts").exists());
    let r=h.post(RESUME,&json!({"request_id":id(),"items":[{"scope":"subagent","mission_id":child,"attempt_id":op}]}),200).await;
    assert_ne!(r["results"][0]["outcome"], "resumed");
    assert_eq!(
        fs::read_to_string(c.0.join("offered"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    h.stop().await;
}
#[tokio::test]
async fn changed_profile_blocks_the_proven_preoffer_even_under_live_parent() {
    let c = Case::new();
    prepare(&c, "general", false);
    let h = start(&c).await;
    let t = target(&h).await;
    let file = c.0.join(".pi/agent/models.json");
    let raw = fs::read_to_string(&file).unwrap();
    fs::write(file, raw.replace("fixture-only", "different-fixture")).unwrap();
    let r = h
        .post(RESUME, &json!({"request_id":id(),"items":[t]}), 200)
        .await;
    assert_eq!(r["results"][0]["outcome"], "blocked");
    assert!(!c.0.join("offered").exists());
    h.stop().await;
}

#[tokio::test]
async fn subscription_rejection_reaches_the_parent_without_the_raw_provider_body() {
    let c = Case::new();
    prepare(&c, "general", true);
    fs::write(c.0.join("subscription-inactive"), "").unwrap();
    let h = start(&c).await;
    let plan = h
        .poll("/v1/plan", |v| v["turns"][0]["status"] == "completed")
        .await;
    let reply = plan["turns"][0]["assistant_text"].as_str().unwrap();
    assert!(
        reply.contains("subscription is inactive or expired"),
        "{reply}"
    );
    let expected = "403 · subscription_inactive · Your subscription is inactive or expired.";
    assert!(reply.contains(expected), "{reply}");
    assert!(!reply.contains("private-provider-payload"));
    let db = db(&c).await;
    let failure: String = sqlx::query_scalar(
        "SELECT json_extract(envelope,'$.event.error') FROM chat_stream_events
         WHERE scope='subagent' AND json_extract(envelope,'$.event.type')='turn_finished'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(failure, "subscription_inactive");
    let detail: String = sqlx::query_scalar(
        "SELECT json_extract(envelope,'$.event.error_detail') FROM chat_stream_events
         WHERE scope='subagent' AND json_extract(envelope,'$.event.type')='turn_finished'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(detail, expected);
    db.close().await;
    h.stop().await;
}

#[tokio::test]
async fn mistyped_tool_is_recoverable_but_unauthorized_success_is_not() {
    for (reported_success, expected) in
        [(false, "child delivered"), (true, "child did not deliver")]
    {
        let c = Case::new();
        prepare(&c, "general", true);
        fs::write(c.0.join("tool-typo"), "").unwrap();
        if reported_success {
            fs::write(c.0.join("unexpected-tool-success"), "").unwrap();
        }
        let h = start(&c).await;
        let plan = h
            .poll("/v1/plan", |v| v["turns"][0]["status"] == "completed")
            .await;
        assert_eq!(plan["turns"][0]["assistant_text"], expected);
        h.stop().await;
    }
}

#[tokio::test]
async fn pi_native_retry_keeps_the_completed_tool_result_in_the_same_turn() {
    let c = Case::new();
    prepare(&c, "general", true);
    fs::write(c.0.join("transient-524"), "").unwrap();
    let h = start(&c).await;
    let plan = h
        .poll("/v1/plan", |v| v["turns"][0]["status"] == "completed")
        .await;
    assert_eq!(plan["turns"][0]["assistant_text"], "child delivered");
    assert_eq!(
        fs::read_to_string(c.0.join("offered"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    assert_eq!(
        fs::read_to_string(c.0.join("child-tool-effects")).unwrap(),
        "once\n"
    );
    h.stop().await;
}

// The exact report the plan reproduces: longer than the Host's streamed preview
// bound, with a Unicode finding that must survive delivery and storage intact.
fn long_report() -> String {
    let finding = "\n\nFINAL-FINDING: 报告完整送达 · the child retries the provider request once.";
    let prefix = "Explore report\n\n";
    let filler = 9015 - prefix.chars().count() - finding.chars().count();
    let report = format!("{prefix}{}{finding}", "e".repeat(filler));
    assert_eq!(report.chars().count(), 9015);
    report
}

#[tokio::test]
async fn background_explore_accepts_followup_and_publishes_one_durable_completion() {
    let c = Case::new();
    prepare(&c, "explore", true);
    fs::write(c.0.join("background"), "").unwrap();
    let h = start(&c).await;
    let plan = h
        .poll("/v1/plan", |v| v["turns"][0]["status"] == "completed")
        .await;
    assert_eq!(plan["turns"][0]["assistant_text"], "child delivered");
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while !c.0.join("offered").exists() {
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("Host should offer one background prompt");

    let followup = id();
    h.post("/v1/plan/turns",&json!({"request_id":followup,"text":"check the background worker","project_ids":[],
        "agent_selection":{"profile_id":null,"configuration":{"agent_id":"pi","model":"local/a","options":{}}}}),202).await;
    let plan = h
        .poll("/v1/plan", |v| v["turns"][1]["status"] == "completed")
        .await;
    assert_eq!(plan["turns"][1]["assistant_text"], "child delivered");
    assert_eq!(
        fs::read_to_string(c.0.join("offered"))
            .unwrap()
            .lines()
            .count(),
        1
    );

    fs::write(c.0.join("release-background"), "").unwrap();
    let pool = db(&c).await;
    let terminal = "SELECT count(*) FROM chat_stream_events WHERE scope='plan'
       AND json_extract(envelope,'$.event.type')='subagent_updated'
       AND json_extract(envelope,'$.event.run.status')='completed'";
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while sqlx::query_scalar::<_, i64>(terminal)
            .fetch_one(&pool)
            .await
            .unwrap()
            == 0
        {
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("Host should publish background completion after Captain settles");
    pool.close().await;
    h.stop().await;

    let h = Host::start(&c).await;
    let pool = db(&c).await;
    let (status, report): (String, String) = sqlx::query_as(
        "SELECT r.status,x.final_report FROM subagent_runs r
         JOIN subagent_attempts x ON x.child_id=r.id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(status, "completed");
    assert_eq!(report, "Background findings");
    assert_eq!(
        sqlx::query_scalar::<_, i64>(terminal)
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        fs::read_to_string(c.0.join("offered"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    pool.close().await;
    assert_eq!(
        h.post("/v1/agents/pi/probe", &Value::Null, 200).await["status"],
        "ready"
    );
    h.post("/v1/plan/turns",&json!({"request_id":id(),"text":"read the background report","project_ids":[],
        "agent_selection":{"profile_id":null,"configuration":{"agent_id":"pi","model":"local/a","options":{}}}}),202).await;
    let plan = h
        .poll("/v1/plan", |v| v["turns"][2]["status"] == "completed")
        .await;
    assert_eq!(plan["turns"][2]["assistant_text"], "child delivered");
    h.stop().await;
}

#[tokio::test]
async fn explore_final_report_reaches_the_parent_whole_and_is_stored_apart_from_the_preview() {
    let c = Case::new();
    prepare(&c, "explore", true);
    fs::write(c.0.join("long-report"), "").unwrap();
    let h = start(&c).await;
    let plan = h
        .poll("/v1/plan", |v| v["turns"][0]["status"] == "completed")
        .await;
    // The parent script's own assertions passed, so it read the exact 9,015
    // characters, its stable worker identity, and no streamed progress.
    assert_eq!(plan["turns"][0]["assistant_text"], "child delivered");
    let report = long_report();
    // The tool result the parent actually received carries the whole report.
    let raw = fs::read_to_string(c.0.join("parent-receipts")).unwrap();
    let content: Value = serde_json::from_str(raw.lines().next().unwrap()).unwrap();
    let delivered = content[0]["text"].as_str().unwrap();
    assert!(delivered.contains(&report), "incomplete report inline");
    assert!(!delivered.contains("Checking the child evidence"));
    let pool = db(&c).await;
    let (child, preview, stored, summary, truncated, worker): (
        String,
        String,
        Option<String>,
        String,
        i64,
        String,
    ) = sqlx::query_as(
        "SELECT x.child_id,x.reply,x.final_report,json_extract(s.result_json,'$.summary'),
         json_extract(s.result_json,'$.truncated'),json_extract(s.result_json,'$.worker_id')
         FROM subagent_attempts x JOIN subagent_runs s ON s.id=x.child_id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    // Progress stays in the child transcript, bounded by its preview, and is
    // never mistaken for the report.
    assert!(
        preview.starts_with("Checking the child evidence"),
        "{preview}"
    );
    assert!(preview.chars().count() <= 8192);
    assert_ne!(preview, report);
    assert_eq!(stored.as_deref(), Some(report.as_str()));
    assert_eq!(summary, report);
    assert_eq!(truncated, 0);
    assert_eq!(worker, child);
    let progress: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM chat_stream_events WHERE scope='subagent'
         AND json_extract(envelope,'$.event.type')='text_delta'
         AND json_extract(envelope,'$.event.delta') LIKE 'Checking the child evidence%'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(progress >= 1, "child progress was not kept in child chat");
    pool.close().await;
    h.stop().await;
}

#[tokio::test]
async fn empty_terminal_response_after_tool_use_is_never_a_final_report() {
    let c = Case::new();
    prepare(&c, "explore", true);
    fs::write(c.0.join("empty-final"), "").unwrap();
    let h = start(&c).await;
    let plan = h
        .poll("/v1/plan", |v| v["turns"][0]["status"] == "completed")
        .await;
    assert_eq!(plan["turns"][0]["assistant_text"], "child did not deliver");
    let pool = db(&c).await;
    let (record, preview, stored, finalized): (String, String, Option<String>, bool) =
        sqlx::query_as(
            "SELECT x.state,x.reply,x.final_report,s.result_json IS NOT NULL
             FROM subagent_attempts x JOIN subagent_runs s ON s.id=x.child_id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
    pool.close().await;
    assert_eq!(preview, "");
    assert_eq!(stored, None);
    assert!(!finalized);
    assert_ne!(record, "completed");
    h.stop().await;
}
