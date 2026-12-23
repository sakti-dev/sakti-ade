//! Production Host, registered owners, SQLite, Code Mode helper and the Pi RPC subprocess.
//! Only the remote provider is replaced. Fixture seeds contain no provider proof or result.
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
use std::{fs, os::unix::fs::PermissionsExt, process::Command};
use support::{Case, id};

const GET: &str = "/v1/workspace/recovery";
const POST: &str = "/v1/workspace/recovery/resume-all";
async fn setup(kind: &str, cut: &str) -> (Case, Host, Value) {
    let case = Case::new();
    let python = fs::read_link(case.0.join("python3")).unwrap();
    let exe = case.0.join("onboarding-pi-peer");
    fs::write(
        &exe,
        format!(
            "#!{}\n{}",
            python.display(),
            include_str!("assessment_workspace_continuity_fixtures/pi.py")
        ),
    )
    .unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
    let profile = case.0.join(".pi/agent");
    fs::create_dir_all(&profile).unwrap();
    fs::write(
        profile.join("models.json"),
        json!({"providers":{"fixture":{"baseUrl":"http://127.0.0.1:1/v1",
        "api":"openai-completions","apiKey":"test-only","models":[{"id":"a","name":"a"}]}}})
        .to_string(),
    )
    .unwrap();
    let host = Host::start(&case).await;
    assert_eq!(
        host.post("/v1/agents/pi/probe", &Value::Null, 200).await["status"],
        "ready"
    );
    fs::write(case.0.join(cut), "").unwrap();
    let proc = Command::new(python)
        .arg("-B")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/assessment_workspace_continuity_fixtures/seed.py"
        ))
        .arg(case.0.join("data"))
        .arg(kind)
        .output()
        .unwrap();
    assert!(
        proc.status.success(),
        "{}",
        String::from_utf8_lossy(&proc.stderr)
    );
    let data = serde_json::from_slice(&proc.stdout).unwrap();
    (case, host, data)
}
async fn appeared(host: &Host, state: &str) -> Value {
    let rows = host
        .poll(GET, |v| {
            v["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["scope"] == "assessment" && r["state"] == state)
        })
        .await;
    rows["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["scope"] == "assessment" && r["state"] == state)
        .unwrap()
        .clone()
}
fn request(r: &Value) -> Value {
    json!({"request_id":id(),"items":[{"scope":"assessment","mission_id":r["mission_id"],"attempt_id":r["attempt_id"]}]})
}
fn logs(case: &Case) -> usize {
    fs::read_to_string(case.0.join("assessment-wire.jsonl"))
        .unwrap_or_default()
        .lines()
        .count()
}
async fn db(c: &Case) -> SqlitePool {
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(SqliteConnectOptions::new().filename(c.database()))
        .await
        .unwrap()
}
async fn count(c: &Case, sql: &'static str) -> i64 {
    let pool = db(c).await;
    let value = sqlx::query_scalar::<_, i64>(sql)
        .fetch_one(&pool)
        .await
        .unwrap();
    pool.close().await;
    value
}
async fn resume(host: &Host, case: &Case, row: &Value) {
    assert_eq!(logs(case), 0);
    fs::remove_file(case.0.join("before-offer")).unwrap();
    let (a, b) = (request(row), request(row));
    let (x, y) = tokio::join!(host.post(POST, &a, 200), host.post(POST, &b, 200));
    let mut outcomes = [
        x["results"][0]["outcome"].as_str().unwrap(),
        y["results"][0]["outcome"].as_str().unwrap(),
    ];
    outcomes.sort();
    assert_eq!(outcomes, ["resumed", "stale"]);
    // Reconstruct the original caller after an unobserved success; admission is not executed again.
    assert_eq!(host.post(POST, &a, 200).await, x);
    assert_eq!(host.post(POST, &b, 200).await, y);
}

#[tokio::test]
async fn exact_worker_notice_gets_one_advice_without_a_worker_action() {
    let (case, h, d) = setup("worker", "before-offer").await;
    let row = appeared(&h, "resumable").await;
    assert_ne!(row["mission_id"], d["mission"]);
    resume(&h, &case, &row).await;
    let path = format!(
        "/v1/missions/{}/work-slices/api/attempts/{}/recovery",
        d["mission"].as_str().unwrap(),
        d["worker"].as_str().unwrap()
    );
    let result = h.poll(&path, |v| v["state"] == "ready").await;
    assert_eq!(result["advice"]["action"], "ask_user");
    assert_eq!(result["assessment_attempts"].as_array().unwrap().len(), 2);
    assert_eq!(
        count(&case, "SELECT count(*) FROM assessment_advisories").await,
        1
    );
    assert_eq!(
        count(&case, "SELECT count(*) FROM worker_commands").await,
        0
    );
    assert_eq!(logs(&case), 1);
    h.stop().await;
}
#[tokio::test]
async fn changed_worker_evidence_blocks_preoffer_recovery() {
    let (case, h, _) = setup("worker", "before-offer").await;
    let row = appeared(&h, "resumable").await;
    let pool = db(&case).await;
    sqlx::query("UPDATE worker_runs SET output='updated diagnosis'")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    assert_eq!(
        appeared(&h, "blocked").await["mission_id"],
        row["mission_id"]
    );
    assert_eq!(
        h.post(POST, &request(&row), 200).await["results"][0]["outcome"],
        "blocked"
    );
    assert_eq!(logs(&case), 0);
    h.stop().await;
}
#[tokio::test]
async fn partial_is_history_and_cannot_publish_or_be_reoffered() {
    let (case, h, d) = setup("worker", "after-offer").await;
    let row = appeared(&h, "blocked").await;
    let path = format!(
        "/v1/missions/{}/work-slices/api/attempts/{}/recovery",
        d["mission"].as_str().unwrap(),
        d["worker"].as_str().unwrap()
    );
    let v = h.poll(&path, |v| v["state"] == "unavailable").await;
    assert!(v["advice"].is_null());
    assert_eq!(v["assessment_attempts"][0]["text"], "unsettled partial");
    assert_eq!(
        h.post(POST, &request(&row), 200).await["results"][0]["outcome"],
        "blocked"
    );
    assert_eq!(logs(&case), 1);
    assert_eq!(
        count(&case, "SELECT count(*) FROM assessment_advisories").await,
        0
    );
    h.stop().await;
}
async fn parked_merge() -> (Case, Host, String, Value) {
    let (case, h, r) = setup("merge", "before-offer").await;
    let url = format!(
        "/v1/missions/{}/merge",
        r["build"]["mission_id"].as_str().unwrap()
    );
    h.post(
        &url,
        &json!({"request_id":id(),"review_id":r["review_id"]}),
        202,
    )
    .await;
    h.poll(&url, |v| v["projects"][1]["state"] == "conflict")
        .await;
    h.post(&format!("{url}/repair"),&json!({"request_id":id(),"review_id":r["review_id"],"project_id":r["projects"][1]["project_id"]}),202).await;
    let row = appeared(&h, "resumable").await;
    (case, h, url, row)
}
#[tokio::test]
async fn changed_merge_checkout_blocks_the_original_assignment() {
    let (case, h, _, row) = parked_merge().await;
    fs::write(case.0.join("data/1/data.json"), "changed after assessment").unwrap();
    assert_eq!(
        appeared(&h, "blocked").await["attempt_id"],
        row["attempt_id"]
    );
    assert_eq!(
        h.post(POST, &request(&row), 200).await["results"][0]["outcome"],
        "blocked"
    );
    assert_eq!(logs(&case), 0);
    assert_eq!(
        count(&case, "SELECT count(*) FROM assessment_advisories").await,
        0
    );
    h.stop().await;
}
#[tokio::test]
async fn recovered_merge_candidate_is_advisory_not_acceptance() {
    let (case, h, url, row) = parked_merge().await;
    let before = count(&case, "SELECT version FROM lifecycle_state").await;
    let head = || {
        Command::new("git")
            .arg("-C")
            .arg(case.0.join("data/1"))
            .args(["rev-parse", "refs/heads/main"])
            .output()
            .unwrap()
            .stdout
    };
    let oid = head();
    resume(&h, &case, &row).await;
    let v = h.poll(&url, |v| v["assessment_advice"].is_object()).await;
    assert_eq!(v["state"], "awaiting_approval");
    assert_eq!(v["assessment_advice"]["candidate_commit"], "a".repeat(40));
    assert_eq!(
        count(
            &case,
            "SELECT count(*) FROM mission_merge_steps WHERE state='accepted'"
        )
        .await,
        0
    );
    assert_eq!(
        count(&case, "SELECT count(*) FROM assessment_advisories").await,
        1
    );
    assert_eq!(
        count(&case, "SELECT version FROM lifecycle_state").await,
        before
    );
    assert_eq!(head(), oid);
    assert_eq!(logs(&case), 1);
    h.stop().await;
}
